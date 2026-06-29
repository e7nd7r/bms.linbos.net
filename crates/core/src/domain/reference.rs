//! Reference / bibliography domain type (DES-002 §references, DES-004 §17). A
//! `:Reference` is a verbatim bibliographic citation; authorship is kept as the
//! raw `authorVerbatim`/`editorVerbatim` strings (no `:Person` parsing in v1).
//! Species cite references via `(:Species)-[:CITED_IN]->(:Reference)`.
//!
//! References are not top entities in v1 — they carry no researcher code, so the
//! type-prefixed `id` (`reference_<ulid>`) is the only stable handle. `year` is
//! the raw stored string (often a bare year, but bibliographic years may carry
//! suffixes like `1857a`); a typed numeric year is a later refinement.

/// A `:Reference` row as loaded from Neo4j. Every bibliographic field is
/// optional — legacy records are unevenly populated and empty strings are
/// normalised to `None` by the repository mapper.
#[derive(Clone, Debug)]
pub struct Reference {
    pub reference_id: String,
    pub reference_type: Option<String>,
    pub title: Option<String>,
    pub author_verbatim: Option<String>,
    pub editor_verbatim: Option<String>,
    pub year: Option<String>,
    pub journal_or_edited_book: Option<String>,
    pub volume: Option<String>,
    pub pages: Option<String>,
    pub place_published: Option<String>,
    pub publisher: Option<String>,
    pub url: Option<String>,
    pub family: Option<String>,
}
