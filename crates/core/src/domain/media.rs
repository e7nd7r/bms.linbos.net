//! Media domain types (DES-002.003 polymorphic media, DES-008 :Media umbrella).
//! F3-01 exposes the `:Image` concrete type as a core entity any taxon can be
//! depicted in. The presigned `url(size)` field is a media-serving concern
//! (DES-003 / F4) and is deferred — F3-01 surfaces metadata only.

/// An `:Image` (under the `:Media` umbrella) as loaded from Neo4j. Keyed on the
/// shared `mediaId`. `notes` maps the stored `caption` property.
#[derive(Clone, Debug)]
pub struct Image {
    pub media_id: String,
    pub mime: Option<String>,
    pub bytes: Option<i64>,
    pub notes: Option<String>,
}
