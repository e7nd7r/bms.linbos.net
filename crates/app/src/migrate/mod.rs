//! Disposable MySQL → Neo4j migration ETL (DES-001: `app migrate`).
//!
//! Deliberately **self-contained and pragmatic** — it does not route through
//! the layered `core`/`entomology` stack. It is thrown away at final cutover
//! (HANDOFF §3), so clarity and idempotency matter more than architecture.
//!
//! Stage-1 semantics (DES-001): one-way, idempotent projection into a staging
//! graph. Re-running `bms migrate <concern>` converges to the same result.

mod collections;
mod determinations;
mod distribution;
mod localities;
mod media;
mod people;
mod personnel_lookup;
mod projects;
mod references;
mod sink;
mod source;
mod specimens;
mod taxonomy;

use crate::cli::Concern;
use anyhow::Result;

pub async fn run(concern: Concern) -> Result<()> {
    let mysql = source::Source::from_env().await?;
    let neo = sink::Sink::from_env().await?;
    tracing::info!(?concern, "migrate: connected to MySQL source + Neo4j sink");

    // DES-002 order. `All` runs every implemented concern in order.
    if matches!(concern, Concern::All | Concern::Taxonomy) {
        taxonomy::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::People) {
        people::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::Projects) {
        projects::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::References) {
        references::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::Distribution) {
        distribution::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::Localities) {
        localities::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::Collections) {
        collections::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::Specimens) {
        specimens::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::Determinations) {
        determinations::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::Media) {
        media::project(&mysql, &neo).await?;
    }

    tracing::info!("migrate: done");
    Ok(())
}
