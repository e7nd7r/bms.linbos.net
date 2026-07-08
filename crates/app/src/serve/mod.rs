//! `bms serve` — the API front door (EPIC002-F1, DES-004).
//!
//! Wires the cross-cutting concerns the thin `app` crate owns (DES-001): config
//! (figment), observability (OpenTelemetry), a Neo4j pool, and the axum router
//! hosting the async-graphql endpoint + ops endpoints. **F1 scaffold: no domain
//! schema yet** — `Query.capabilities` is the only GraphQL field.

mod config;
mod graphql;
mod http;
mod media;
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
use bms_core::auth::workos::{WorkOsProvider, WorkOsSettings};
use bms_core::infra::{CloudProvider, MediaStorageConfig};
use bms_core::repositories::idempotency::IdempotencyRepo;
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
    // The idempotency-key uniqueness constraint backstops safe mutation retries
    // (DES-004 §7); ensured here so a fresh DB is self-sufficient.
    IdempotencyRepo::ensure_constraints(&graph)
        .await
        .context("ensuring :IdempotencyKey constraint")?;

    // Local session signing key — loaded from (or generated at) the configured
    // path, published as JWKS so the local provider verifies its own tokens
    // through the same path a federated provider would (DES-007).
    let session_keys = Arc::new(
        SessionKeys::load_or_generate(Path::new(&cfg.auth.local.signing_key_path))
            .context("loading local session signing key")?,
    );

    // Compose the provider registry. Local is always on (DES-007); WorkOS is
    // registered only when configured so the same binary ships to deployments
    // that don't use it.
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(LocalProvider::new(
        graph.clone(),
        Arc::clone(&session_keys),
    )));
    if let Some(workos) = build_workos(&cfg)? {
        tracing::info!("WorkOS provider enabled");
        registry.register(Arc::new(workos));
    }
    let registry = Arc::new(registry);

    // Seed the break-glass admin if configured (idempotent — DES-007 §Bootstrap).
    bootstrap_admin(&graph, &cfg.auth.bootstrap)
        .await
        .context("bootstrapping admin")?;

    let authenticator: Arc<dyn Authenticator> = Arc::new(ProviderAuthenticator::new(
        Arc::clone(&registry),
        graph.clone(),
    ));

    // Media object storage (DES-008) — one provider shared by the GraphQL media
    // resolvers (presigned URLs) and the REST upload/serve handlers.
    let cloud = Arc::new(
        CloudProvider::new(&MediaStorageConfig {
            bucket: cfg.media.bucket.clone(),
            endpoint: cfg.media.endpoint.clone(),
            region: cfg.media.region.clone(),
            access_key: cfg.media.access_key.clone(),
            secret_key: cfg.media.secret_key.clone(),
            path_style: cfg.media.path_style,
            presign_ttl_seconds: cfg.media.presign_ttl_seconds,
        })
        .context("initialising media storage provider")?,
    );

    let state = AppState {
        schema: graphql::build_schema(graph.clone(), Arc::clone(&cloud)),
        graph,
        authenticator,
        registry,
        session_keys,
        token_ttl: cfg.auth.local.token_ttl(),
        prometheus: telemetry.prometheus.clone(),
        cloud,
        media_max_upload_bytes: cfg.media.max_upload_bytes,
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

/// Build the WorkOS provider from config when `BMS_AUTH_WORKOS_ENABLED=true`.
/// Returns `Ok(None)` when disabled; errors if enabled but a required field
/// (client id / JWKS URL / issuer) is missing — fail fast rather than register a
/// half-configured provider that can never verify a token.
fn build_workos(cfg: &ServeConfig) -> Result<Option<WorkOsProvider>> {
    let w = &cfg.auth.workos;
    if !w.enabled {
        return Ok(None);
    }
    let require = |field: &str, val: &Option<String>| -> Result<String> {
        val.clone()
            .filter(|s| !s.trim().is_empty())
            .with_context(|| format!("BMS_AUTH_WORKOS_ENABLED is set but {field} is missing"))
    };
    let settings = WorkOsSettings {
        client_id: require("BMS_AUTH_WORKOS_CLIENT_ID", &w.client_id)?,
        jwks_url: require("BMS_AUTH_WORKOS_JWKS_URL", &w.jwks_url)?,
        issuer: require("BMS_AUTH_WORKOS_ISSUER", &w.issuer)?,
        jwks_cache_ttl: cfg.auth.jwks_cache_ttl(),
    };
    Ok(Some(WorkOsProvider::new(settings)))
}

/// Seed the break-glass admin from `BMS_AUTH_BOOTSTRAP_ADMIN_*` (DES-007
/// §Bootstrap admin). Fires only when all required vars are set; idempotent, so
/// safe to leave configured across restarts. Seeds a **local** admin only — the
/// recommended onboarding path even when WorkOS is the main IdP: bootstrap a
/// local admin, log in, then `createUser` to invite the first WorkOS admin
/// (`providerId: workos`, `subject:` their WorkOS `sub`). A direct WorkOS
/// bootstrap can come later if the manual step proves painful.
async fn bootstrap_admin(graph: &Graph, cfg: &BootstrapAdminConfig) -> Result<()> {
    let (Some(provider_id), Some(subject)) = (cfg.provider_id.as_deref(), cfg.subject.as_deref())
    else {
        return Ok(()); // not configured — nothing to seed
    };
    if provider_id != "local" {
        tracing::warn!(
            provider_id,
            "bootstrap admin only supports the local provider; seed a local admin, then \
             invite this provider's admin via the createUser mutation"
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
