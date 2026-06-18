//! GraphQL surface for `bms-entomology` (async-graphql, code-first). Entity
//! objects (`Specimen`/`CollectionEvent`/`Locality`), their forward edges, the
//! request-scoped loaders, and the `EntomologyQuery` root fragment. Composed
//! into the schema root by the app via `MergedObject` (DES-004 §2).

pub mod collection_event;
pub mod loaders;
pub mod locality;
pub mod query;
pub mod specimen;
mod support;

pub use query::EntomologyQuery;

use async_graphql::{Context, Result};
use neo4rs::Graph;

/// Pull the shared Neo4j pool out of the schema data.
fn graph<'a>(ctx: &Context<'a>) -> Result<&'a Graph> {
    ctx.data::<Graph>()
        .map_err(|_| bms_core::api::auth::coded_error("INTERNAL", "database unavailable"))
}

/// Map a repository error to an opaque GraphQL error (no internal leakage).
fn internal(e: anyhow::Error) -> async_graphql::Error {
    tracing::error!(error = ?e, "entomology repository error");
    bms_core::api::auth::coded_error("INTERNAL", "internal error")
}

/// Map a DataLoader error (`Arc<anyhow::Error>`) to an opaque GraphQL error.
fn loader_err(e: std::sync::Arc<anyhow::Error>) -> async_graphql::Error {
    tracing::error!(error = ?e, "entomology dataloader error");
    bms_core::api::auth::coded_error("INTERNAL", "internal error")
}
