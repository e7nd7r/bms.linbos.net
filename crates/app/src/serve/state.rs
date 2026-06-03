//! Shared axum application state (DES-004 §1 — single front door, axum DI).

use neo4rs::Graph;
use prometheus::Registry;

use super::graphql::BmsSchema;

/// Cloneable handle injected into every handler. `Graph` and `Registry` are
/// cheap `Arc`-backed clones; `BmsSchema` is `Arc` internally too.
#[derive(Clone)]
pub struct AppState {
    /// Neo4j connection pool (shared driver).
    pub graph: Graph,
    /// The composed GraphQL schema.
    pub schema: BmsSchema,
    /// Prometheus registry backing `/metrics`; `None` when the pull endpoint is off.
    pub prometheus: Option<Registry>,
}
