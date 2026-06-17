//! Determination domain type (DES-004 §17). A `:Determination` records an
//! identification event linking a specimen/taxon to a name at a point in time.
//! DES-004 treats it as a core entity (any taxon can carry determinations).
//!
//! F3-01 scope: identity + `date` + `current`. The `ofTaxon` (→ `Taxon`) and
//! `by` (→ `Agent`) traversals are deferred until those types land (F3-03+).

/// A `:Determination` row as loaded from Neo4j. `date` is surfaced as the raw
/// stored string for F3-01; a typed `Date` scalar (with the partial-date
/// `dateFlag`) is a later refinement.
#[derive(Clone, Debug)]
pub struct Determination {
    pub determination_id: String,
    pub date: Option<String>,
    pub current: bool,
}
