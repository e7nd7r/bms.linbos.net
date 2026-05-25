//! Shared resolver for legacy attribution FKs that point at `_personnel`.
//!
//! `_collection.CollectedBy`, `_specimen.PreparedBy`, `_specimen.DeterminedBy`,
//! `_dethistory.DeterminedBy` etc. are heterogeneous in the legacy DB — some
//! rows hold `_personnel.id` (numeric string like `"1"`), others hold
//! `_personnel.ShortName` (e.g. `"enrique_gonzalez"`). Same dual-lookup
//! pattern the People slice used to wire `_group_personnel.GroupId/PersonId`.
//!
//! DES-002.001: returns the **agentCode** (= personCode or groupCode, which
//! both equal the original `_personnel.ShortName`). Cross-cutting edges from
//! callers then `MATCH (a:Agent {agentCode: $code})` regardless of whether
//! the agent is a `:Person` or `:Group`.

use super::source::{cell, cell_i64, Source};
use anyhow::Result;
use std::collections::HashMap;

pub struct PersonnelLookup {
    by_id: HashMap<i64, String>,
    by_short: HashMap<String, String>,
}

impl PersonnelLookup {
    pub async fn load(src: &Source) -> Result<Self> {
        let mut by_id = HashMap::new();
        let mut by_short = HashMap::new();
        for row in src.rows("SELECT id, ShortName FROM `_personnel`").await? {
            let Some(short) = cell(&row, "ShortName") else {
                continue;
            };
            // ShortName IS the agentCode (personCode for non-groups,
            // groupCode for groups — same value either way).
            if let Some(id) = cell_i64(&row, "id") {
                by_id.insert(id, short.clone());
            }
            by_short.insert(short.clone(), short);
        }
        Ok(Self { by_id, by_short })
    }

    /// Resolve a raw FK string (id-as-string OR ShortName) to the agentCode,
    /// or `None` if dangling.
    pub fn resolve(&self, raw: &str) -> Option<String> {
        if let Ok(id) = raw.parse::<i64>() {
            if let Some(r) = self.by_id.get(&id) {
                return Some(r.clone());
            }
        }
        self.by_short.get(raw).cloned()
    }
}
