//! Within-ETL lookup tables that bridge concerns.
//!
//! With DES-002.001 dropping `legacyRef` / `legacyKey` from non-top entities
//! that previously served as cross-concern MATCH keys (e.g. Specimens →
//! References via `_reference|<id>`), we need an in-memory bridge: each
//! producing concern (`references`, `projects`) registers its
//! `legacy_id → surrogate_id` mapping; downstream concerns (`specimens`,
//! `media`, …) consume it to wire cross-graph edges.
//!
//! Lives only for the duration of a single `app migrate` invocation;
//! discarded when the binary exits.

use std::collections::HashMap;

#[derive(Default)]
pub struct LookupRegistry {
    /// `_reference.ReferenceNo` → `:Reference.referenceId` (ULID).
    pub references: HashMap<i64, String>,
    /// `_projects.id` → `:Project.projectId` (ULID).
    pub projects: HashMap<i64, String>,
}

impl LookupRegistry {
    pub fn new() -> Self {
        Self::default()
    }
}
