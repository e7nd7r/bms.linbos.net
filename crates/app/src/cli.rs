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

/// Migration concerns, in DES-002 ETL order. Only `taxonomy` is implemented
/// so far (EPIC001-F2-02); the rest land as the ETL iterates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Concern {
    /// Run every implemented concern in order.
    All,
    /// `_kingdom…_specie` spine → `(:Taxon:<Rank>)` + `HAS_PARENT`.
    Taxonomy,
}
