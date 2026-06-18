//! Specimen domain type (entomology; DES-002, DES-004 §17). A `:Entomology:Specimen`
//! — a curated physical specimen. Boundary-crossing edges (its species via the
//! current determination, its collection event) are resolved on the GraphQL
//! `Specimen` object, which `bms-entomology` owns and which may name `bms-core`
//! types (the one-way `entomology → core` dependency).
//!
//! Coordinates/dates are stored as strings in the legacy-migrated graph and are
//! surfaced as-is for F3-02 (typed scalars are a later refinement).

#[derive(Clone, Debug)]
pub struct Specimen {
    pub specimen_id: String,
    pub specimen_code: String,
    pub type_status: Option<String>,
    pub stage_sex: Option<String>,
    pub storage: Option<String>,
    pub abundance: Option<String>,
    pub medium: Option<String>,
    pub date_prepared: Option<String>,
}
