//! Shared axum application state (DES-004 §1 — single front door, axum DI).

use std::sync::Arc;
use std::time::Duration;

use bms_core::api::auth::Authenticator;
use bms_core::auth::jwt::SessionKeys;
use bms_core::auth::registry::ProviderRegistry;
use bms_core::infra::CloudProvider;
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
    /// Resolves a bearer token to an authenticated `:User` (DES-007) — the
    /// provider registry behind the bearer middleware.
    pub authenticator: Arc<dyn Authenticator>,
    /// The same registry, exposed directly so the `/v1/auth/login` handler can
    /// dispatch a password login by `providerId` (DES-007 §POST /v1/auth/login).
    pub registry: Arc<ProviderRegistry>,
    /// Local-provider signing keys — mint session tokens at login and serve the
    /// public half at `/v1/auth/local/jwks`.
    pub session_keys: Arc<SessionKeys>,
    /// Issued-token lifetime (DES-007 §BMS-issued session JWT).
    pub token_ttl: Duration,
    /// Prometheus registry backing `/metrics`; `None` when the pull endpoint is off.
    pub prometheus: Option<Registry>,
    /// S3/MinIO media storage — presigned serving + upload (DES-008).
    pub cloud: Arc<CloudProvider>,
    /// Per-file image upload cap in bytes (DES-008 §Upload semantics).
    pub media_max_upload_bytes: u64,
}
