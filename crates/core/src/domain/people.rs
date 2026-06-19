//! People & organisations domain types (DES-002 agents, DES-004 §17). `:Person`
//! and `:Group` carry the `:Agent` umbrella label (DES-002); `:Organization`
//! stands alone. Core entities — browsable in `bms-core` without any subdiscipline.
//!
//! The `Agent` GraphQL interface (Person | Group) is deferred to F3-04, where a
//! field first returns it (`Specimen.preparedBy`, `CollectionEvent.collectedBy`);
//! `displayName` is exposed as a plain field on each type meanwhile.

/// A `:Person:Agent`. `display_name` is `coalesce(fullName, personCode)` so it
/// is always present (the `Agent.displayName` contract).
#[derive(Clone, Debug)]
pub struct Person {
    pub person_id: String,
    pub person_code: String,
    pub display_name: String,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub email: Option<String>,
    pub country: Option<String>,
}

/// A `:Group:Agent` (an organising collective, e.g. an expedition team).
#[derive(Clone, Debug)]
pub struct Group {
    pub group_id: String,
    pub group_code: String,
    /// `coalesce(name, groupCode)`.
    pub display_name: String,
}

/// An `:Organization` (institution / collection holder, e.g. IBUNAM). Keyed on
/// the stored `orgId`.
#[derive(Clone, Debug)]
pub struct Organization {
    pub org_id: String,
    pub organization_code: String,
    pub name: String,
    pub country: Option<String>,
}
