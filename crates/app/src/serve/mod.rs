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

use std::sync::Arc;

use anyhow::{Context, Result};
use bms_core::api::auth::{Authenticator, DenyAll};
use bms_core::repositories::user::UserRepo;
use neo4rs::Graph;
use tokio::net::TcpListener;
use tokio::signal;

use config::ServeConfig;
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

    // F2-01: deny-all authenticator (no identity provider yet). F2-02 replaces
    // this with the real provider registry.
    let authenticator: Arc<dyn Authenticator> = Arc::new(DenyAll);

    let state = AppState {
        schema: graphql::build_schema(graph.clone()),
        graph,
        authenticator,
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
