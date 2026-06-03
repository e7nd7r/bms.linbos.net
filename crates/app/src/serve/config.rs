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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Neo4jConfig {
    pub uri: String,
    pub user: String,
    pub password: String,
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
