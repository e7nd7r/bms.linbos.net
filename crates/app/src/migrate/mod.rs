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
mod lookup;
mod media;
mod people;
mod personnel_lookup;
mod projects;
mod references;
mod sink;
mod source;
mod specimens;
mod taxonomy;
mod users;

use crate::cli::Concern;
use anyhow::Result;
use lookup::LookupRegistry;

pub async fn run(concern: Concern) -> Result<()> {
    let mysql = source::Source::from_env().await?;
    let neo = sink::Sink::from_env().await?;
    tracing::info!(?concern, "migrate: connected to MySQL source + Neo4j sink");

    // DES-002.002 (F0-04): operational subgraph schema lands at the start so
    // every concern can stamp `createdBy = DATASET_OWNER_USER_ID` without
    // referential-integrity worries. The dataset-owner `:User` row itself
    // (Felipe Arturo Noguera) plus its `:IS_PERSON` link to the catalogue
    // are written at the END of migration, once the People concern has
    // populated his `:Person` row.
    users::ensure_schema(&neo).await?;

    // Within-ETL bridge for cross-concern joins (DES-002.001 dropped the
    // `legacyRef` keys those used to use). Producing concerns register
    // `legacy_id → surrogate_id`; downstream concerns consume.
    let mut registry = LookupRegistry::new();

    // DES-002 order. `All` runs every implemented concern in order.
    if matches!(concern, Concern::All | Concern::Taxonomy) {
        taxonomy::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::People) {
        people::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::Projects) {
        projects::project(&mysql, &neo, &mut registry).await?;
    }
    if matches!(concern, Concern::All | Concern::References) {
        references::project(&mysql, &neo, &mut registry).await?;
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
        specimens::project(&mysql, &neo, &registry).await?;
    }
    if matches!(concern, Concern::All | Concern::Determinations) {
        determinations::project(&mysql, &neo).await?;
    }
    if matches!(concern, Concern::All | Concern::Media) {
        media::project(&mysql, &neo).await?;
    }

    // F0-04: write the dataset-owner `:User` + `:IS_PERSON` edge now that
    // every concern (including People) has run. Idempotent — re-runs just
    // refresh the scalar properties on the existing row.
    users::upsert_dataset_owner(&neo).await?;

    tracing::info!("migrate: done");
    Ok(())
}
