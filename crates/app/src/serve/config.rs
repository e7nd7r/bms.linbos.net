//! Runtime configuration for `bms serve`.
//!
//! Built with [`figment`] as a layered provider stack: in-code defaults →
//! optional `bms.toml` file → environment (env wins). The OpenTelemetry knobs
//! honour the **standard OTel environment variables** verbatim (DES-004 §9) so
//! anyone who has deployed OTel before recognises them; BMS extras are
//! namespaced `BMS_*`. Because those env names have mixed prefixes and don't
//! nest, [`Env::map`] rewrites each onto its dotted figment key.

use std::time::Duration;

use figment::{
    providers::{Env, Format, Serialized, Toml},
    Figment,
};
use serde::{Deserialize, Serialize};

/// Parsed `serve` configuration. Built once at startup by [`ServeConfig::load`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServeConfig {
    /// Address the axum server binds to (`BMS_HTTP_ADDR`, default `0.0.0.0:8080`).
    pub http_addr: String,
    /// Neo4j connection (shared with the migrate ETL's sink).
    pub neo4j: Neo4jConfig,
    /// Observability (DES-004 §9).
    pub otel: OtelConfig,
    /// Authentication (DES-007).
    pub auth: AuthConfig,
    /// Media object storage + serving (DES-008).
    pub media: MediaConfig,
}

/// Authentication configuration (DES-007 §Local-provider configuration +
/// §Bootstrap admin + §WorkOS provider).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthConfig {
    pub local: LocalAuthConfig,
    pub bootstrap: BootstrapAdminConfig,
    pub workos: WorkOsAuthConfig,
    /// `BMS_OIDC_JWKS_CACHE_TTL_SECONDS` — JWKS cache lifetime for federated
    /// providers (DES-007 §Configuration matrix). Default 3600.
    pub jwks_cache_ttl_seconds: u64,
}

/// WorkOS federation provider knobs (DES-007 §WorkOS provider). Off by default;
/// registered only when `enabled` (so the same binary ships to deployments that
/// don't use WorkOS). No auto-provisioning — admins invite users explicitly.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkOsAuthConfig {
    /// `BMS_AUTH_WORKOS_ENABLED` — register the provider.
    pub enabled: bool,
    /// `BMS_AUTH_WORKOS_CLIENT_ID` — also the expected token `aud`.
    pub client_id: Option<String>,
    /// `BMS_AUTH_WORKOS_JWKS_URL` — JWKS endpoint for signature verification.
    pub jwks_url: Option<String>,
    /// `BMS_AUTH_WORKOS_ISSUER` — expected `iss` (and registry routing key).
    pub issuer: Option<String>,
}

/// Local password provider knobs (DES-007 §Local-provider configuration).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalAuthConfig {
    /// `BMS_AUTH_LOCAL_SIGNING_KEY_PATH` — RSA private key for session JWTs,
    /// generated at first startup if absent.
    pub signing_key_path: String,
    /// `BMS_AUTH_LOCAL_TOKEN_TTL_SECONDS` — session lifetime; capped at 3600 in
    /// v1 (no refresh tokens — DES-007 Open Question 1).
    pub token_ttl_seconds: u64,
}

/// Break-glass admin seeded at startup (DES-007 §Bootstrap admin). All three
/// must be set for bootstrap to fire; safe to remove after the first run.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BootstrapAdminConfig {
    pub provider_id: Option<String>,
    pub subject: Option<String>,
    pub password: Option<String>,
}

/// Maximum session TTL in v1 (DES-007 — no refresh tokens yet).
const MAX_TOKEN_TTL_SECONDS: u64 = 3600;

impl LocalAuthConfig {
    /// Session TTL as a [`Duration`], clamped to the v1 ceiling.
    pub fn token_ttl(&self) -> Duration {
        Duration::from_secs(self.token_ttl_seconds.min(MAX_TOKEN_TTL_SECONDS))
    }
}

impl AuthConfig {
    /// JWKS cache lifetime for federated providers as a [`Duration`].
    pub fn jwks_cache_ttl(&self) -> Duration {
        Duration::from_secs(self.jwks_cache_ttl_seconds)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Neo4jConfig {
    pub uri: String,
    pub user: String,
    pub password: String,
}

/// S3-compatible media storage (MinIO in dev, AWS S3 in prod) — DES-008 storage
/// layout + presigned serving. Env names mirror the ETL's (`S3_*`) so the API
/// and migration share one bucket configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaConfig {
    /// `S3_BUCKET`, default `bms-media`.
    pub bucket: String,
    /// `S3_ENDPOINT`, default `http://127.0.0.1:9000` (MinIO).
    pub endpoint: String,
    /// `S3_REGION`, default `us-east-1` (MinIO ignores it; AWS needs it).
    pub region: String,
    /// `S3_ACCESS_KEY`.
    pub access_key: String,
    /// `S3_SECRET_KEY`.
    pub secret_key: String,
    /// `BMS_MEDIA_PATH_STYLE`, default `true` — path-style addressing, required
    /// by MinIO; AWS accepts it too.
    pub path_style: bool,
    /// `BMS_MEDIA_PRESIGN_TTL_SECONDS`, default `3600` — presigned-URL lifetime.
    pub presign_ttl_seconds: u32,
    /// `BMS_MEDIA_MAX_UPLOAD_BYTES`, default 25 MiB — per-file image upload cap
    /// (DES-008 §Upload semantics).
    pub max_upload_bytes: u64,
}

/// OpenTelemetry + Prometheus configuration (DES-004 §9 "Configuration" table).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtelConfig {
    /// `OTEL_SDK_DISABLED=true` fully disables the SDK (handy for `cargo test`).
    pub sdk_disabled: bool,
    /// `OTEL_SERVICE_NAME`, default `bms-api`.
    pub service_name: String,
    /// `OTEL_SERVICE_VERSION`, default the crate version.
    pub service_version: String,
    /// `OTEL_EXPORTER_OTLP_ENDPOINT`. **When unset, OTLP export is disabled** —
    /// spans/metrics are still recorded in-process for the Prometheus endpoint.
    pub otlp_endpoint: Option<String>,
    /// `BMS_PROMETHEUS_ENABLED`, default `true` — mounts the `/metrics` pull endpoint.
    pub prometheus_enabled: bool,
    /// `BMS_OTEL_FAIL_ON_INIT_ERROR`, default `true` — fail fast if SDK init fails.
    pub fail_on_init_error: bool,
    /// `OTEL_LOG_LEVEL`, default `info` — threshold for the **stdout** log sink.
    pub stdout_log_level: String,
    /// `BMS_OTEL_LOG_LEVEL`, default `info` — independent threshold for the
    /// **OTLP logs** sink (set `warn` in prod to trim paid log volume).
    pub otlp_log_level: String,
    /// `OTEL_METRIC_EXPORT_INTERVAL` ms, default `60000` — OTLP metric push cadence.
    pub metric_export_interval_ms: u64,
}

impl Default for ServeConfig {
    fn default() -> Self {
        Self {
            http_addr: "0.0.0.0:8080".to_string(),
            neo4j: Neo4jConfig {
                uri: "bolt://127.0.0.1:7687".to_string(),
                user: "neo4j".to_string(),
                password: "devpassword".to_string(),
            },
            otel: OtelConfig {
                sdk_disabled: false,
                service_name: "bms-api".to_string(),
                service_version: env!("CARGO_PKG_VERSION").to_string(),
                otlp_endpoint: None,
                prometheus_enabled: true,
                fail_on_init_error: true,
                stdout_log_level: "info".to_string(),
                otlp_log_level: "info".to_string(),
                metric_export_interval_ms: 60_000,
            },
            auth: AuthConfig {
                local: LocalAuthConfig {
                    signing_key_path: "/var/lib/bms/local-signing-key.pem".to_string(),
                    token_ttl_seconds: 3600,
                },
                bootstrap: BootstrapAdminConfig::default(),
                workos: WorkOsAuthConfig::default(),
                jwks_cache_ttl_seconds: 3600,
            },
            media: MediaConfig {
                bucket: "bms-media".to_string(),
                endpoint: "http://127.0.0.1:9000".to_string(),
                region: "us-east-1".to_string(),
                access_key: "minio".to_string(),
                secret_key: "miniopassword".to_string(),
                path_style: true,
                presign_ttl_seconds: 3600,
                max_upload_bytes: 25 * 1024 * 1024,
            },
        }
    }
}

/// The standard env vars we honour, paired with the dotted figment key each
/// maps onto. Restricting the env provider to exactly these (via `Env::only`)
/// keeps the rest of the process environment out of the config.
const ENV_KEYS: &[(&str, &str)] = &[
    ("BMS_HTTP_ADDR", "http_addr"),
    ("NEO4J_URI", "neo4j.uri"),
    ("NEO4J_USER", "neo4j.user"),
    ("NEO4J_PASSWORD", "neo4j.password"),
    ("S3_BUCKET", "media.bucket"),
    ("S3_ENDPOINT", "media.endpoint"),
    ("S3_REGION", "media.region"),
    ("S3_ACCESS_KEY", "media.access_key"),
    ("S3_SECRET_KEY", "media.secret_key"),
    ("BMS_MEDIA_PATH_STYLE", "media.path_style"),
    ("BMS_MEDIA_PRESIGN_TTL_SECONDS", "media.presign_ttl_seconds"),
    ("BMS_MEDIA_MAX_UPLOAD_BYTES", "media.max_upload_bytes"),
    ("OTEL_SDK_DISABLED", "otel.sdk_disabled"),
    ("OTEL_SERVICE_NAME", "otel.service_name"),
    ("OTEL_SERVICE_VERSION", "otel.service_version"),
    ("OTEL_EXPORTER_OTLP_ENDPOINT", "otel.otlp_endpoint"),
    ("BMS_PROMETHEUS_ENABLED", "otel.prometheus_enabled"),
    ("BMS_OTEL_FAIL_ON_INIT_ERROR", "otel.fail_on_init_error"),
    ("OTEL_LOG_LEVEL", "otel.stdout_log_level"),
    ("BMS_OTEL_LOG_LEVEL", "otel.otlp_log_level"),
    (
        "OTEL_METRIC_EXPORT_INTERVAL",
        "otel.metric_export_interval_ms",
    ),
    (
        "BMS_AUTH_LOCAL_SIGNING_KEY_PATH",
        "auth.local.signing_key_path",
    ),
    (
        "BMS_AUTH_LOCAL_TOKEN_TTL_SECONDS",
        "auth.local.token_ttl_seconds",
    ),
    (
        "BMS_AUTH_BOOTSTRAP_ADMIN_PROVIDER_ID",
        "auth.bootstrap.provider_id",
    ),
    ("BMS_AUTH_BOOTSTRAP_ADMIN_SUBJECT", "auth.bootstrap.subject"),
    (
        "BMS_AUTH_BOOTSTRAP_ADMIN_PASSWORD",
        "auth.bootstrap.password",
    ),
    ("BMS_AUTH_WORKOS_ENABLED", "auth.workos.enabled"),
    ("BMS_AUTH_WORKOS_CLIENT_ID", "auth.workos.client_id"),
    ("BMS_AUTH_WORKOS_JWKS_URL", "auth.workos.jwks_url"),
    ("BMS_AUTH_WORKOS_ISSUER", "auth.workos.issuer"),
    (
        "BMS_OIDC_JWKS_CACHE_TTL_SECONDS",
        "auth.jwks_cache_ttl_seconds",
    ),
];

impl ServeConfig {
    /// Load defaults → `bms.toml` (if present) → env. Env values win.
    pub fn load() -> anyhow::Result<Self> {
        let only: Vec<&str> = ENV_KEYS.iter().map(|(env, _)| *env).collect();
        let env = Env::raw().only(&only).map(|key| {
            ENV_KEYS
                .iter()
                .find(|(env, _)| key == *env)
                .map(|(_, dotted)| (*dotted).into())
                .unwrap_or_else(|| key.as_str().into())
        });

        let mut cfg: ServeConfig = Figment::new()
            .merge(Serialized::defaults(ServeConfig::default()))
            .merge(Toml::file("bms.toml"))
            .merge(env)
            .extract()?;

        // An explicitly-empty endpoint means "disabled", same as unset.
        if cfg
            .otel
            .otlp_endpoint
            .as_deref()
            .is_some_and(|e| e.trim().is_empty())
        {
            cfg.otel.otlp_endpoint = None;
        }
        Ok(cfg)
    }
}

impl OtelConfig {
    /// OTLP metric push cadence as a [`Duration`].
    pub fn metric_export_interval(&self) -> Duration {
        Duration::from_millis(self.metric_export_interval_ms)
    }
}
