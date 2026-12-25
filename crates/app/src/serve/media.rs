//! Media byte-serving + upload REST surface (DES-008 §REST surface, EPIC002-F4).
//!
//! - `GET /v1/media/{mediaId}` — 302 to a presigned URL for the original.
//! - `GET /v1/media/{mediaId}/{size}` — 302 to a presigned rendition (the
//!   DES-003-compatible image alias; `original` serves the stored bytes).
//! - `POST /v1/media` — multipart image upload (content-type negotiated;
//!   non-image types are `415`).
//!
//! Bytes never flow through the API — every response redirects to object
//! storage. `GET` is VIEWER+, `POST` is EDITOR+ (enforced by route layers).

use axum::extract::{Multipart, Path, State};
use axum::http::header::LOCATION;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use bms_core::actions::media::{
    ensure_rendition, sniff_supported_image, store_image, Rendition, RENDITION_LARGE,
    RENDITION_MEDIUM, RENDITION_THUMB,
};
use bms_core::api::auth::codes;
use bms_core::api::auth::AuthContext;
use bms_core::domain::media::Media;
use bms_core::repositories::media::MediaRepo;
use serde::Serialize;

use super::http::problem;
use super::state::AppState;

const MEDIA_PREFIX: &str = "media_";
const SPECIES_PREFIX: &str = "species_";

/// `GET /v1/media/{mediaId}` — redirect to the presigned original.
pub async fn serve_original(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let media = match load(&state, &id).await {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    match state.cloud.presign_get(&media.object_key).await {
        Ok(url) => redirect(url),
        Err(e) => {
            tracing::error!(error = ?e, "presigning media original failed");
            problem(500, "INTERNAL")
        }
    }
}

/// `GET /v1/media/{mediaId}/{size}` — redirect to a presigned rendition
/// (`thumb`/`medium`/`large`), or the original for `original`. Unknown sizes are
/// `415` (reserved for type-specific sub-routes).
pub async fn serve_rendition(
    State(state): State<AppState>,
    Path((id, size)): Path<(String, String)>,
) -> Response {
    let media = match load(&state, &id).await {
        Ok(m) => m,
        Err(resp) => return resp,
    };
    let rendition = match size.to_ascii_lowercase().as_str() {
        "original" => {
            return match state.cloud.presign_get(&media.object_key).await {
                Ok(url) => redirect(url),
                Err(e) => {
                    tracing::error!(error = ?e, "presigning media original failed");
                    problem(500, "INTERNAL")
                }
            };
        }
        "thumb" => RENDITION_THUMB,
        "medium" => RENDITION_MEDIUM,
        "large" => RENDITION_LARGE,
        _ => return problem(415, "UNSUPPORTED_MEDIA_TYPE"),
    };
    serve_generated_rendition(&state, &media, rendition).await
}

async fn serve_generated_rendition(
    state: &AppState,
    media: &Media,
    rendition: Rendition,
) -> Response {
    let key = match ensure_rendition(&state.cloud, media, rendition).await {
        Ok(k) => k,
        Err(e) => {
            tracing::error!(error = ?e, "generating rendition failed");
            return problem(500, "INTERNAL");
        }
    };
    match state.cloud.presign_get(&key).await {
        Ok(url) => redirect(url),
        Err(e) => {
            tracing::error!(error = ?e, "presigning rendition failed");
            problem(500, "INTERNAL")
        }
    }
}

/// Success body for `POST /v1/media`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UploadResponse {
    id: String,
    media_code: String,
    media_type: String,
    mime: String,
    bytes: i64,
    width: Option<i64>,
    height: Option<i64>,
}

/// `POST /v1/media` — multipart image upload. Reads the `file` part plus optional
/// `caption` / `mediaCode` / `depictsId` text parts. The declared and sniffed
/// content types must both be a supported image type, else `415`.
pub async fn upload(
    State(state): State<AppState>,
    auth: axum::Extension<AuthContext>,
    mut multipart: Multipart,
) -> Response {
    let mut file_bytes: Option<Vec<u8>> = None;
    let mut caption: Option<String> = None;
    let mut media_code: Option<String> = None;
    let mut depicts_id: Option<String> = None;

    loop {
        let field = match multipart.next_field().await {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) => {
                // Body-limit overflow surfaces here as a 413-ish multipart error.
                tracing::warn!(error = %e, "media upload: malformed multipart");
                return problem(413, "MEDIA_TOO_LARGE");
            }
        };
        match field.name().map(str::to_owned).as_deref() {
            Some("file") => match field.bytes().await {
                Ok(b) => file_bytes = Some(b.to_vec()),
                Err(e) => {
                    tracing::warn!(error = %e, "media upload: reading file part failed");
                    return problem(413, "MEDIA_TOO_LARGE");
                }
            },
            Some("caption") => caption = field.text().await.ok(),
            Some("mediaCode") => media_code = field.text().await.ok(),
            Some("depictsId") => depicts_id = field.text().await.ok(),
            _ => {}
        }
    }

    let Some(bytes) = file_bytes else {
        return problem(400, "MISSING_FILE");
    };
    if bytes.len() as u64 > state.media_max_upload_bytes {
        return problem(413, "MEDIA_TOO_LARGE");
    }

    // Sniff the real content type; reject anything not a supported image (v1).
    let mime = match sniff_supported_image(&bytes) {
        Some(m) => m,
        None => return problem(415, "UNSUPPORTED_MEDIA_TYPE"),
    };

    // A `depictsId` (a `species_` global id) links the media to its taxon.
    let taxon_id = depicts_id
        .as_deref()
        .and_then(|d| d.strip_prefix(SPECIES_PREFIX));

    match store_image(
        &state.cloud,
        &state.graph,
        &auth.user_id,
        &bytes,
        mime,
        caption.as_deref(),
        media_code.as_deref(),
        taxon_id,
    )
    .await
    {
        Ok(media) => (
            StatusCode::CREATED,
            Json(UploadResponse {
                id: format!("{MEDIA_PREFIX}{}", media.media_id),
                media_code: media.media_code,
                media_type: media.media_type.as_stored().to_string(),
                mime: media.mime.unwrap_or_default(),
                bytes: media.bytes,
                width: media.width,
                height: media.height,
            }),
        )
            .into_response(),
        Err(e) => {
            tracing::error!(error = ?e, "media upload: store failed");
            problem(500, "INTERNAL")
        }
    }
}

// --- helpers ---------------------------------------------------------------

/// Load a media record by global id, or the REST error response to return:
/// `NOT_FOUND` for a bad id / missing record, and `NO_BYTES_ON_DISK` for a
/// record whose bytes were never stored (DES-008 §Image).
// The error is a whole HTTP response, built at most once per request, so its
// size doesn't matter here.
#[allow(clippy::result_large_err)]
async fn load(state: &AppState, id: &str) -> Result<Media, Response> {
    let media_id = id
        .strip_prefix(MEDIA_PREFIX)
        .ok_or_else(|| problem(404, codes::NOT_FOUND))?;
    let media = MediaRepo::new(&state.graph)
        .find_by_id(media_id)
        .await
        .map_err(|e| {
            tracing::error!(error = ?e, "media lookup failed");
            problem(500, "INTERNAL")
        })?
        .ok_or_else(|| problem(404, codes::NOT_FOUND))?;
    if !media.has_bytes() {
        return Err(problem(404, "NO_BYTES_ON_DISK"));
    }
    Ok(media)
}

/// 302 redirect to a presigned object-storage URL.
fn redirect(url: String) -> Response {
    match axum::http::HeaderValue::from_str(&url) {
        Ok(value) => (StatusCode::FOUND, [(LOCATION, value)]).into_response(),
        Err(_) => problem(500, "INTERNAL"),
    }
}
