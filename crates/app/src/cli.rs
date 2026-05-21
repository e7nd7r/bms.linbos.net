//! CLI definition for the `bms` binary.
//!
//! Two subcommands (DES-001): `serve` runs the axum API server (GraphQL +
//! targeted REST); `migrate` is the **disposable** MySQL→Neo4j + media→S3 ETL.
//! Phase A: both are no-op stubs.

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Parser)]
#[command(
    name = "bms",
    version,
    about = "Biodiversity Management System — bms.linbos.net"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run the API server (axum; async-graphql + targeted REST). Phase A: stub.
    Serve,
    /// Run the disposable migration ETL (MySQL→Neo4j). Idempotent; staging.
    Migrate {
        /// Which concern to project (DES-002 order).
        #[arg(value_enum, default_value_t = Concern::All)]
        concern: Concern,
    },
}

/// Migration concerns, in DES-002 ETL order. Implemented incrementally as the
/// ETL iterates (the rest land per DES-002 order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Concern {
    /// Run every implemented concern in DES-002 order.
    All,
    /// `_kingdom…_specie` spine → `(:Taxon:<Rank>)` + `HAS_PARENT` + synonyms.
    Taxonomy,
    /// `_personnel`/`_Authors`/`_group_personnel` → `:Person`/`:Group`/
    /// `:Organization` (`:Agent` umbrella) + `HAS_MEMBER`/`AFFILIATED_WITH`.
    People,
    /// `_projects` + `_project_sp` M2M → `:Project` + `(:Taxon)-[:IN_PROJECT]->`.
    /// Requires Taxonomy to already be projected (species nodes exist).
    Projects,
    /// `_reference` → `:Reference`; `_referencelinks` T=2 →
    /// `(:Species)-[:CITED_IN]->(:Reference)`. Specimen citations (T=1)
    /// land with the Specimens slice. Requires Taxonomy.
    References,
    /// `_specie.Distribution` CSV → `:Area {scheme:"linbos-mx-state"}` +
    /// `(:Species)-[:OCCURS_IN]->(:Area)`. Generic, core. Requires Taxonomy.
    Distribution,
    /// `_locallity` → `:Locality:Entomology` (first principle-7 namespacing).
    /// `AT_LOCALITY` edges land with the Collections slice.
    Localities,
    /// `_collection` → `:CollectionEvent:Entomology` + `AT_LOCALITY` (to
    /// Localities) + `COLLECTED_BY` (to People `:Agent`). Requires Localities + People.
    Collections,
    /// `_specimen` → `:Specimen:Entomology` + `FROM_COLLECTION` +
    /// `PREPARED_BY` (Agent) + `DEPOSITED_AT` (Organization) + `HAS_NOTE`
    /// (specimen notes) + the deferred T=1 specimen citation. Requires
    /// Taxonomy + People + Collections + References.
    Specimens,
    /// `_specimen.DeterminedBy/DateDetermined` (current) + `_dethistory` →
    /// `:Determination:Entomology` event nodes + `HAS_DETERMINATION` +
    /// `DETERMINED_BY` + `OF_TAXON`. Requires Taxonomy + People + Specimens.
    Determinations,
    /// `_images` → `:Image` + `DEPICTS` + `PHOTOGRAPHED_BY`; legacy filesystem
    /// → S3 bucket (DES-003). Requires Taxonomy + People; legacy media files
    /// available at `LEGACY_MEDIA_PATH`; MinIO/S3 reachable at `S3_*`.
    Media,
}
