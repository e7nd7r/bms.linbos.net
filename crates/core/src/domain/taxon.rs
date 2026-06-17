//! Taxon domain types (DES-002 §taxonomy, DES-004 §17). A `:Taxon` carries a
//! rank sub-label (`:Taxon:Species`, `:Taxon:Genus`, …); F3-01 exposes the
//! species rank as the GraphQL `Species` type. The general `Taxon` type and the
//! parent/synonym traversals are deferred to a later slice.
//!
//! Pure value objects. As with [`crate::domain::user`], the rank/status enums
//! derive `async_graphql::Enum` so one type serves the repository, resolvers,
//! and the GraphQL surface (the pragmatic DES-001 exception).

use async_graphql::Enum;

/// Taxonomic rank. Stored lowercase in Neo4j (`"species"`); exposed
/// SCREAMING_SNAKE at the API boundary (DES-004 §2). Full Linnaean ladder per
/// DES-004 §17, plus `SUBKINGDOM` which the migrated catalogue uses.
#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum TaxonRank {
    Kingdom,
    Subkingdom,
    Phylum,
    Subphylum,
    Class,
    Subclass,
    Order,
    Suborder,
    Superfamily,
    Family,
    Subfamily,
    Tribe,
    Genus,
    Subgenus,
    Species,
}

impl TaxonRank {
    /// Parse the stored lowercase Neo4j rank string.
    pub fn from_stored(s: &str) -> Option<Self> {
        Some(match s {
            "kingdom" => Self::Kingdom,
            "subkingdom" => Self::Subkingdom,
            "phylum" => Self::Phylum,
            "subphylum" => Self::Subphylum,
            "class" => Self::Class,
            "subclass" => Self::Subclass,
            "order" => Self::Order,
            "suborder" => Self::Suborder,
            "superfamily" => Self::Superfamily,
            "family" => Self::Family,
            "subfamily" => Self::Subfamily,
            "tribe" => Self::Tribe,
            "genus" => Self::Genus,
            "subgenus" => Self::Subgenus,
            "species" => Self::Species,
            _ => return None,
        })
    }
}

/// Whether a taxon name is accepted or a synonym (DES-004 §17). Stored lowercase.
#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum TaxonomicStatus {
    Accepted,
    Synonym,
}

impl TaxonomicStatus {
    pub fn from_stored(s: &str) -> Option<Self> {
        match s {
            "accepted" => Some(Self::Accepted),
            "synonym" => Some(Self::Synonym),
            _ => None,
        }
    }
}

/// A `:Taxon:Species` row as loaded from Neo4j. The GraphQL `Species` object
/// wraps this. F3-01 scope: identity + name + rank/status; parent/synonym
/// traversals and audit stamps are deferred to later F3 slices.
#[derive(Clone, Debug)]
pub struct Species {
    pub taxon_id: String,
    pub taxon_code: String,
    pub scientific_name: String,
    pub canonical_name: Option<String>,
    /// Maps the stored `nameAuthorship` property (DES field name: `authorship`).
    pub authorship: Option<String>,
    pub rank: TaxonRank,
    pub status: TaxonomicStatus,
}
