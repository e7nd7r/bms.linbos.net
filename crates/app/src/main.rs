//! `bms` — application front door.
//!
//! Per DES-001 this crate stays thin: it parses the CLI, initializes
//! cross-cutting concerns, and dispatches to a bounded context. `serve` runs
//! the axum API (EPIC002-F1); `migrate` is the disposable ETL.

// Declared-but-not-yet-wired bounded contexts (one-way: entomology -> core).
// `as _` keeps the dependency intentional and warning-free until they are used
// by the API schema (EPIC002-F3).
use bms_core as _;
use bms_entomology as _;

mod cli;
mod migrate;
mod serve;

use anyhow::Result;
use clap::Parser;
use cli::{Cli, Command};

#[tokio::main]
async fn main() -> Result<()> {
    // Config (ETL `.env`, serve `bms.toml`) is loaded per-command; ignore if absent.
    let _ = dotenvy::dotenv();

    match Cli::parse().command {
        // `serve` installs its own (OpenTelemetry) tracing subscriber, so it
        // must own logging init — don't set a global subscriber before it runs.
        Command::Serve => serve::run().await?,
        Command::Migrate { concern } => {
            init_basic_tracing();
            migrate::run(concern).await?;
        }
    }

    Ok(())
}

/// Plain stdout tracing for the disposable ETL path.
fn init_basic_tracing() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
}
