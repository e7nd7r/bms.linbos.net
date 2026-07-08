//! Media use-cases (DES-008): store an uploaded image (bytes already validated
//! by the caller) and generate on-demand image renditions.
//!
//! Renditions are cached in object storage under a deterministic key
//! (`derived/image/<mediaId>/<kind>.jpg`) and generated on first request, per
//! DES-003/DES-008. The `:DERIVED_FROM` graph records that would let us inspect
//! / garbage-collect them are deferred — the deterministic key is enough to
//! serve and cache v1 renditions.

use std::io::Cursor;

use anyhow::{anyhow, Context, Result};
use image::ImageFormat;
use neo4rs::Graph;
use sha2::{Digest, Sha256};
use ulid::Ulid;

use crate::domain::media::Media;
use crate::infra::CloudProvider;
use crate::repositories::media::{MediaRepo, NewImage};

/// The image rendition sizes served on demand (long-side pixel target). `kind`
/// is the object-key + `DerivedKind` suffix.
#[derive(Copy, Clone)]
pub struct Rendition {
    pub kind: &'static str,
    pub long_side: u32,
}

pub const RENDITION_THUMB: Rendition = Rendition {
    kind: "RENDITION_THUMB",
    long_side: 250,
};
pub const RENDITION_MEDIUM: Rendition = Rendition {
    kind: "RENDITION_MEDIUM",
    long_side: 600,
};
pub const RENDITION_LARGE: Rendition = Rendition {
    kind: "RENDITION_LARGE",
    long_side: 1000,
};

/// The content types accepted for image upload → the file extension used in the
/// object key. Anything not listed is `415 UNSUPPORTED_MEDIA_TYPE`.
pub fn image_ext_for_mime(mime: &str) -> Option<&'static str> {
    match mime {
        "image/jpeg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

/// Sniff the actual content type of uploaded bytes (magic numbers, not the
/// client-declared header) and return its canonical MIME iff it is a supported
/// image type. `None` → the caller responds `415`. Guards against uploading a
/// disguised payload with a lying `Content-Type` (DES-008 §Security).
pub fn sniff_supported_image(bytes: &[u8]) -> Option<&'static str> {
    match infer::get(bytes).map(|t| t.mime_type()) {
        Some("image/jpeg") => Some("image/jpeg"),
        Some("image/png") => Some("image/png"),
        Some("image/webp") => Some("image/webp"),
        _ => None,
    }
}

/// Ensure the named rendition of `media` exists in storage and return its object
/// key. Cheap when already cached (an existence check); otherwise fetches the
/// original, resizes preserving aspect ratio, and uploads a JPEG.
pub async fn ensure_rendition(
    cloud: &CloudProvider,
    media: &Media,
    rendition: Rendition,
) -> Result<String> {
    let derived_key = format!("derived/image/{}/{}.jpg", media.media_id, rendition.kind);
    if cloud.exists(&derived_key).await? {
        return Ok(derived_key);
    }
    let original = cloud
        .get(&media.object_key)
        .await?
        .ok_or_else(|| anyhow!("original bytes missing for {}", media.media_id))?;
    let decoded = image::load_from_memory(&original).context("decoding image for rendition")?;
    // `thumbnail` scales down to fit within the box, preserving aspect ratio.
    let resized = decoded.thumbnail(rendition.long_side, rendition.long_side);
    let mut buf = Vec::new();
    resized
        .write_to(&mut Cursor::new(&mut buf), ImageFormat::Jpeg)
        .context("encoding rendition JPEG")?;
    cloud.put(&derived_key, &buf, "image/jpeg").await?;
    Ok(derived_key)
}

/// Store an uploaded image: put the bytes in object storage, probe dimensions,
/// create the `:Media:Image` node (audit-stamped to `caller`), and optionally
/// link it to the taxon it depicts. `mime` must already be a supported image
/// type (the caller enforces the `415` / size policy).
#[allow(clippy::too_many_arguments)]
pub async fn store_image(
    cloud: &CloudProvider,
    graph: &Graph,
    caller: &str,
    bytes: &[u8],
    mime: &str,
    caption: Option<&str>,
    media_code: Option<&str>,
    depicts_taxon_id: Option<&str>,
) -> Result<Media> {
    let ext = image_ext_for_mime(mime).ok_or_else(|| anyhow!("unsupported image mime {mime}"))?;
    let media_id = Ulid::new().to_string();
    let object_key = format!("originals/image/{media_id}.{ext}");

    // Dimensions from the decoded image (best-effort — a corrupt file that got
    // past the sniff still uploads, just without width/height).
    let (width, height) = match image::load_from_memory(bytes) {
        Ok(img) => (Some(img.width() as i64), Some(img.height() as i64)),
        Err(e) => {
            tracing::warn!(error = %e, "could not decode uploaded image for dimensions");
            (None, None)
        }
    };
    let checksum = format!("{:x}", Sha256::digest(bytes));

    cloud.put(&object_key, bytes, mime).await?;

    let media = MediaRepo::new(graph)
        .create_image(
            NewImage {
                media_id: &media_id,
                media_code: media_code.unwrap_or(&media_id),
                mime,
                bytes: bytes.len() as i64,
                checksum: &checksum,
                object_key: &object_key,
                caption,
                width,
                height,
                color_space: None,
            },
            caller,
        )
        .await?;

    if let Some(taxon_id) = depicts_taxon_id {
        MediaRepo::new(graph)
            .link_depicted_taxon(&media.media_id, taxon_id)
            .await?;
    }
    Ok(media)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_image_mimes_map_to_extensions() {
        assert_eq!(image_ext_for_mime("image/jpeg"), Some("jpg"));
        assert_eq!(image_ext_for_mime("image/png"), Some("png"));
        assert_eq!(image_ext_for_mime("image/webp"), Some("webp"));
        assert_eq!(image_ext_for_mime("application/pdf"), None);
        assert_eq!(image_ext_for_mime("audio/ogg"), None);
    }

    #[test]
    fn sniff_accepts_images_and_rejects_others() {
        // PNG magic number → sniffed as image/png regardless of a lying header.
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
        assert_eq!(sniff_supported_image(&png), Some("image/png"));
        // A PDF is not a supported image → 415.
        let pdf = b"%PDF-1.7\n...";
        assert_eq!(sniff_supported_image(pdf), None);
        // Unrecognised bytes → None.
        assert_eq!(sniff_supported_image(b"not-an-image"), None);
    }
}
