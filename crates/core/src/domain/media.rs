//! Media domain types (DES-002.003 polymorphic media, DES-008 `:Media`
//! umbrella). Every media node carries the `:Media` umbrella label plus a
//! type-specific label (`:Image` in v1); `media_type` mirrors the label for
//! queries that don't inspect labels. Image is the only concrete type
//! implemented in v1 — audio/video/3D have their graph seat but no code path.
//!
//! As with [`crate::domain::taxon`], [`MediaType`] derives `async_graphql::Enum`
//! so one type serves the repository, resolvers, and GraphQL surface (the
//! pragmatic DES-001 exception).

use async_graphql::Enum;

/// The concrete kind of a `:Media` node, mirroring its type-specific label.
/// Stored SCREAMING_SNAKE in Neo4j (`mediaType: 'IMAGE'`), exposed the same at
/// the API boundary.
#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum MediaType {
    Image,
    Audio,
    Video,
    #[graphql(name = "MODEL_3D")]
    Model3d,
}

impl MediaType {
    /// Parse the stored `mediaType` string.
    pub fn from_stored(s: &str) -> Option<Self> {
        Some(match s {
            "IMAGE" => Self::Image,
            "AUDIO" => Self::Audio,
            "VIDEO" => Self::Video,
            "MODEL_3D" => Self::Model3d,
            _ => return None,
        })
    }

    pub fn as_stored(self) -> &'static str {
        match self {
            Self::Image => "IMAGE",
            Self::Audio => "AUDIO",
            Self::Video => "VIDEO",
            Self::Model3d => "MODEL_3D",
        }
    }
}

/// A `:Media` node as loaded from Neo4j. The shared fields are the `:Media`
/// contract (DES-008); the image-specific fields are `None` on non-image types
/// and on legacy records the ETL never probed (all migrated records have
/// `bytes = 0` — the source files were absent at migration time).
#[derive(Clone, Debug)]
pub struct Media {
    pub media_id: String,
    /// `coalesce(mediaCode, mediaId)` — always present.
    pub media_code: String,
    pub media_type: MediaType,
    pub mime: Option<String>,
    /// Size of the original asset. `0` marks a record whose bytes were never
    /// stored (DES-008 §Image "NO_BYTES_ON_DISK").
    pub bytes: i64,
    pub checksum: Option<String>,
    /// S3 key relative to the bucket root (e.g. `originals/image/<ulid>.jpg`).
    pub object_key: String,
    pub caption: Option<String>,
    // Image-specific.
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub color_space: Option<String>,
}

impl Media {
    /// Whether the original bytes are actually stored (`bytes > 0`). A record
    /// with no bytes resolves to `NOT_FOUND` rather than a broken URL.
    pub fn has_bytes(&self) -> bool {
        self.bytes > 0
    }
}
