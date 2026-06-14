//! `bms serve` — the API front door (EPIC002-F1, DES-004).
//!
//! Wires the cross-cutting concerns the thin `app` crate owns (DES-001): config
//! (figment), observability (OpenTelemetry), a Neo4j pool, and the axum router
//! hosting the async-graphql endpoint + ops endpoints. **F1 scaffold: no domain
//! schema yet** — `Query.capabilities` is the only GraphQL field.

mod config;
mod graphql;
mod http;
mod observability;
mod state;

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use bms_core::api::auth::Authenticator;
use bms_core::auth::authenticator::ProviderAuthenticator;
use bms_core::auth::credential::LocalCredentialRepo;
use bms_core::auth::jwt::SessionKeys;
use bms_core::auth::local::LocalProvider;
use bms_core::auth::password;
use bms_core::auth::registry::ProviderRegistry;
use bms_core::repositories::user::UserRepo;
use neo4rs::Graph;
use tokio::net::TcpListener;
use tokio::signal;
use ulid::Ulid;

use config::{BootstrapAdminConfig, ServeConfig};
use state::AppState;

/// Boot the API server and run until a shutdown signal arrives.
pub async fn run() -> Result<()> {
    let cfg = ServeConfig::load().context("loading serve config")?;

    // Installs the global tracing subscriber — must happen before any other
    // `tracing` output in this command path (see `main`).
    let telemetry = observability::init(&cfg.otel)?;

    let graph = Graph::new(&cfg.neo4j.uri, &cfg.neo4j.user, &cfg.neo4j.password)
        .await
        .context("connecting to Neo4j (is `docker compose up neo4j` running?)")?;

    // Make the API self-sufficient on a fresh DB: the :User constraints are
    // also created by the migration, but `serve` ensures them too (DES-007).
    UserRepo::new(&graph)
        .ensure_constraints()
        .await
        .context("ensuring :User constraints")?;

    // Local session signing key — loaded from (or generated at) the configured
    // path, published as JWKS so the local provider verifies its own tokens
    // through the same path a federated provider would (DES-007).
    let session_keys = Arc::new(
        SessionKeys::load_or_generate(Path::new(&cfg.auth.local.signing_key_path))
            .context("loading local session signing key")?,
    );

    // Compose the provider registry. Local is always on (DES-007); WorkOS joins
    // in F2-03.
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(LocalProvider::new(
        graph.clone(),
        Arc::clone(&session_keys),
    )));
    let registry = Arc::new(registry);

    // Seed the break-glass admin if configured (idempotent — DES-007 §Bootstrap).
    bootstrap_admin(&graph, &cfg.auth.bootstrap)
        .await
        .context("bootstrapping admin")?;

    let authenticator: Arc<dyn Authenticator> = Arc::new(ProviderAuthenticator::new(
        Arc::clone(&registry),
        graph.clone(),
    ));

    let state = AppState {
        schema: graphql::build_schema(graph.clone()),
        graph,
        authenticator,
        registry,
        session_keys,
        token_ttl: cfg.auth.local.token_ttl(),
        prometheus: telemetry.prometheus.clone(),
    };

    let listener = TcpListener::bind(&cfg.http_addr)
        .await
        .with_context(|| format!("binding {}", cfg.http_addr))?;
    tracing::info!(addr = %cfg.http_addr, "bms serve: listening");

    let result = axum::serve(listener, http::router(state))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("axum server error");

    // Flush + tear down telemetry on the way out regardless of how serve ended.
    telemetry.shutdown();
    tracing::info!("bms serve: stopped");
    result
}

/// Seed the break-glass admin from `BMS_AUTH_BOOTSTRAP_ADMIN_*` (DES-007
/// §Bootstrap admin). Fires only when all required vars are set; idempotent, so
/// safe to leave configured across restarts. Only the local provider is
/// supported in F2-02 (it owns the credential); other providers no-op with a
/// warning until their bootstrap path exists.
async fn bootstrap_admin(graph: &Graph, cfg: &BootstrapAdminConfig) -> Result<()> {
    let (Some(provider_id), Some(subject)) = (cfg.provider_id.as_deref(), cfg.subject.as_deref())
    else {
        return Ok(()); // not configured — nothing to seed
    };
    if provider_id != "local" {
        tracing::warn!(
            provider_id,
            "bootstrap admin requested for a non-local provider; skipping (F2-02 seeds local only)"
        );
        return Ok(());
    }
    let Some(pw) = cfg.password.as_deref() else {
        anyhow::bail!("BMS_AUTH_BOOTSTRAP_ADMIN_PASSWORD is required to bootstrap a local admin");
    };
    password::validate(pw)
        .map_err(|e| anyhow::anyhow!("bootstrap admin password rejected: {e}"))?;
    let hash = password::hash(pw).context("hashing bootstrap admin password")?;
    let user_id = Ulid::new().to_string();
    LocalCredentialRepo::new(graph)
        .bootstrap_admin(subject, &hash, &user_id)
        .await?;
    tracing::info!(subject, "bootstrap admin ensured (local provider)");
    Ok(())
}

/// Resolve on Ctrl-C or SIGTERM.
async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c().await.expect("install Ctrl-C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("install SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
    tracing::info!("shutdown signal received");
}
