//! Media browse GraphQL surface (DES-008, EPIC002-F4): the polymorphic `Media`
//! interface, the `ImageMedia` concrete type (the only one implemented in v1),
//! and the `MediaType` / `ImageSize` / `DerivedKind` enums. `url(size)` returns
//! a presigned URL (works in an `<img>` without a bearer); `derived(kind)`
//! lists derived assets.
//!
//! The `Media` interface carries the image `size` argument on `url` in v1
//! because `ImageMedia` is its only implementer; it generalises when audio /
//! video / 3D concrete types land (their `url` takes a different variant arg).
//! `Node` (DES-004 §2) is not yet established across the schema, so `Media` does
//! not implement it here — that lands with the schema-wide `Node` slice.

use std::sync::Arc;

use async_graphql::{Context, Enum, Error, ErrorExtensions, Interface, Object, Result, ID};

use crate::actions::media::{
    ensure_rendition, Rendition, RENDITION_LARGE, RENDITION_MEDIUM, RENDITION_THUMB,
};
use crate::api::auth::{authenticated, coded_error, codes};
use crate::domain::media::{Media as DomainMedia, MediaType};
use crate::infra::CloudProvider;
use crate::repositories::media::MediaRepo;

/// Type-prefixed global-id prefix for any media node (the umbrella, not the
/// subtype, so id-based dispatch is uniform).
pub const MEDIA_PREFIX: &str = "media_";

/// Requested image rendition (DES-008 §Image). `ORIGINAL` serves the stored
/// bytes; the rest are on-demand renditions cached in object storage.
#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum ImageSize {
    Thumb,
    Medium,
    Large,
    Original,
}

impl ImageSize {
    /// The rendition spec for a non-original size.
    fn rendition(self) -> Option<Rendition> {
        match self {
            ImageSize::Thumb => Some(RENDITION_THUMB),
            ImageSize::Medium => Some(RENDITION_MEDIUM),
            ImageSize::Large => Some(RENDITION_LARGE),
            ImageSize::Original => None,
        }
    }
}

/// Kinds of derived asset (transcoded variants, thumbnails, previews). Only the
/// `RENDITION_*` image kinds are producible in v1; the rest are reserved for
/// audio/video/3D.
#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum DerivedKind {
    RenditionThumb,
    RenditionMedium,
    RenditionLarge,
    Poster,
    HlsPlaylist,
    DashManifest,
    AudioVariant,
    WaveformPreview,
    PreviewRender,
}

impl DerivedKind {
    fn as_stored(self) -> &'static str {
        match self {
            DerivedKind::RenditionThumb => "RENDITION_THUMB",
            DerivedKind::RenditionMedium => "RENDITION_MEDIUM",
            DerivedKind::RenditionLarge => "RENDITION_LARGE",
            DerivedKind::Poster => "POSTER",
            DerivedKind::HlsPlaylist => "HLS_PLAYLIST",
            DerivedKind::DashManifest => "DASH_MANIFEST",
            DerivedKind::AudioVariant => "AUDIO_VARIANT",
            DerivedKind::WaveformPreview => "WAVEFORM_PREVIEW",
            DerivedKind::PreviewRender => "PREVIEW_RENDER",
        }
    }
}

/// The `Media` interface (DES-008). `ImageMedia` is its only implementer in v1.
// The async-graphql `Interface` derive expands the per-field `arg(...)` into
// repeated attribute keys, which clippy flags as duplicated; the generated
// schema is correct.
#[allow(clippy::duplicated_attributes)]
#[derive(Interface)]
#[graphql(
    field(name = "id", ty = "ID"),
    field(name = "media_code", ty = "String"),
    field(name = "media_type", ty = "MediaType"),
    field(name = "mime", ty = "String"),
    field(name = "bytes", ty = "i32"),
    field(name = "caption", ty = "Option<String>"),
    field(
        name = "url",
        ty = "String",
        arg(name = "size", ty = "Option<ImageSize>")
    ),
    field(
        name = "derived",
        ty = "Vec<Media>",
        arg(name = "kind", ty = "Option<DerivedKind>")
    )
)]
pub enum Media {
    Image(ImageMedia),
}

impl Media {
    /// Wrap a domain record in its concrete GraphQL type. v1 only produces
    /// images; other `MediaType`s map here as they gain concrete types.
    pub fn from_domain(m: DomainMedia) -> Self {
        Media::Image(ImageMedia(m))
    }
}

/// The `:Image` concrete type. Wraps the domain record; `url`/`derived` reach
/// object storage via the request-scoped [`CloudProvider`].
pub struct ImageMedia(DomainMedia);

impl From<DomainMedia> for ImageMedia {
    fn from(m: DomainMedia) -> Self {
        ImageMedia(m)
    }
}

#[Object(name = "ImageMedia")]
impl ImageMedia {
    async fn id(&self) -> ID {
        ID(format!("{MEDIA_PREFIX}{}", self.0.media_id))
    }

    async fn media_code(&self) -> String {
        self.0.media_code.clone()
    }

    async fn media_type(&self) -> MediaType {
        self.0.media_type
    }

    async fn mime(&self) -> String {
        self.0
            .mime
            .clone()
            .unwrap_or_else(|| "application/octet-stream".to_string())
    }

    async fn bytes(&self) -> i32 {
        self.0.bytes as i32
    }

    async fn caption(&self) -> Option<String> {
        self.0.caption.clone()
    }

    async fn width(&self) -> Option<i32> {
        self.0.width.map(|v| v as i32)
    }

    async fn height(&self) -> Option<i32> {
        self.0.height.map(|v| v as i32)
    }

    async fn color_space(&self) -> Option<String> {
        self.0.color_space.clone()
    }

    /// A presigned URL for the requested size. `ORIGINAL` serves the stored
    /// bytes; other sizes are generated on demand and cached. A record with no
    /// stored bytes resolves to `NOT_FOUND` (`reason: NO_BYTES_ON_DISK`) rather
    /// than a broken URL.
    async fn url(&self, ctx: &Context<'_>, size: Option<ImageSize>) -> Result<String> {
        if !self.0.has_bytes() {
            return Err(no_bytes_error(&self.0.media_id));
        }
        let cloud = cloud(ctx)?;
        let object_key = match size.unwrap_or(ImageSize::Medium).rendition() {
            None => self.0.object_key.clone(),
            Some(rendition) => ensure_rendition(cloud, &self.0, rendition)
                .await
                .map_err(internal)?,
        };
        cloud.presign_get(&object_key).await.map_err(internal)
    }

    /// Derived assets, optionally filtered to one `kind`. Empty in v1 (renditions
    /// are cached in storage, not recorded as `:DERIVED_FROM` graph nodes yet).
    async fn derived(&self, ctx: &Context<'_>, kind: Option<DerivedKind>) -> Result<Vec<Media>> {
        let graph = ctx.data::<neo4rs::Graph>().map_err(|_| db_unavailable())?;
        let rows = MediaRepo::new(graph)
            .derived(&self.0.media_id, kind.map(|k| k.as_stored()))
            .await
            .map_err(internal)?;
        Ok(rows.into_iter().map(Media::from_domain).collect())
    }
}

// --- query fragment --------------------------------------------------------

/// Media browse; merged into the root `Query` via `CoreQuery`. Returns the
/// polymorphic `Media` interface, so a client fragments on the concrete type
/// (`... on ImageMedia { width }`).
#[derive(Default)]
pub struct MediaQuery;

#[Object]
impl MediaQuery {
    /// Fetch one media record by global id (`media_<ulid>`).
    #[graphql(guard = "authenticated()")]
    async fn media(&self, ctx: &Context<'_>, id: ID) -> Result<Option<Media>> {
        let media_id = id
            .as_str()
            .strip_prefix(MEDIA_PREFIX)
            .ok_or_else(|| coded_error(codes::NOT_FOUND, "not a valid media id"))?;
        let graph = ctx.data::<neo4rs::Graph>().map_err(|_| db_unavailable())?;
        Ok(MediaRepo::new(graph)
            .find_by_id(media_id)
            .await
            .map_err(internal)?
            .map(Media::from_domain))
    }
}

// --- helpers ---------------------------------------------------------------

fn cloud<'a>(ctx: &Context<'a>) -> Result<&'a CloudProvider> {
    ctx.data::<Arc<CloudProvider>>()
        .map(|c| c.as_ref())
        .map_err(|_| coded_error("INTERNAL", "media storage unavailable"))
}

fn db_unavailable() -> Error {
    coded_error("INTERNAL", "database unavailable")
}

/// `NOT_FOUND` with a machine-readable `reason` so clients can distinguish a
/// missing record from one whose bytes were never stored (DES-008 §Image).
fn no_bytes_error(media_id: &str) -> Error {
    Error::new(format!("no stored bytes for media {media_id}")).extend_with(|_, e| {
        e.set("code", codes::NOT_FOUND);
        e.set("reason", "NO_BYTES_ON_DISK");
    })
}

fn internal(e: anyhow::Error) -> Error {
    tracing::error!(error = ?e, "media resolver error");
    coded_error("INTERNAL", "internal error")
}
