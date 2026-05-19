//! CLI definition for the `bms` binary.
//!
//! Two subcommands (DES-001): `serve` runs the axum API server (GraphQL +
//! targeted REST); `migrate` is the **disposable** MySQL→Neo4j + media→S3 ETL.
//! Phase A: both are no-op stubs.

use clap::{Parser, Subcommand};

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
    /// Run the disposable migration ETL (MySQL→Neo4j + media→S3). Phase A: stub.
    Migrate,
}
