//! `bms` — application front door.
//!
//! Per DES-001 this crate stays thin: it parses the CLI, initializes
//! cross-cutting concerns (logging now; axum DI / Neo4j / S3 later), and
//! dispatches to a bounded context. The bounded contexts are declared as
//! dependencies now and wired in Phase C.

// Declared-but-not-yet-wired bounded contexts (one-way: entomology -> core).
// `as _` keeps the dependency intentional and warning-free until Phase C.
use bms_core as _;
use bms_entomology as _;

mod cli;
mod migrate;

use anyhow::Result;
use clap::Parser;
use cli::{Cli, Command};

#[tokio::main]
async fn main() -> Result<()> {
    // Disposable ETL config comes from .env (gitignored); ignore if absent.
    let _ = dotenvy::dotenv();

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    match Cli::parse().command {
        Command::Serve => {
            tracing::info!(
                "`bms serve` — Phase A stub. API server (axum + async-graphql) lands in Phase C (DES-001)."
            );
        }
        Command::Migrate { concern } => {
            migrate::run(concern).await?;
        }
    }

    Ok(())
}
