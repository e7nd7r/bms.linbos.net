//! Shared axum application state (DES-004 §1 — single front door, axum DI).

use std::sync::Arc;

use bms_core::api::auth::Authenticator;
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
    /// Resolves a bearer token to an authenticated `:User` (DES-007). F2-01
    /// ships a deny-all placeholder; F2-02 swaps in the real provider registry.
    pub authenticator: Arc<dyn Authenticator>,
    /// Prometheus registry backing `/metrics`; `None` when the pull endpoint is off.
    pub prometheus: Option<Registry>,
}
