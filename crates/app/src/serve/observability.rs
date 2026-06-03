//! Observability bootstrap (DES-004 §9).
//!
//! OpenTelemetry is the single source of truth for **traces, metrics and
//! logs**. The SDK is initialised once here; signals export via OTLP to a
//! Collector (when `OTEL_EXPORTER_OTLP_ENDPOINT` is set) and metrics are also
//! exposed on a parallel Prometheus pull endpoint. Application code stays
//! vanilla `tracing` — no OTel imports leak into business logic.
//!
//! Policy (DES-004 §9 "SDK initialisation failure"): **fail fast** at startup
//! when `BMS_OTEL_FAIL_ON_INIT_ERROR=true` (the default). Runtime exporter
//! failures never bring the process down — the batch processors queue + drop.

use anyhow::{Context, Result};
use opentelemetry::trace::TracerProvider as _;
use opentelemetry::KeyValue;
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_otlp::{LogExporter, MetricExporter, SpanExporter, WithExportConfig};
use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::{Sampler, SdkTracerProvider};
use opentelemetry_sdk::Resource;
use opentelemetry_semantic_conventions::resource::SERVICE_VERSION;
use prometheus::Registry;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

use super::config::OtelConfig;

/// Handle to the initialised SDK providers. Held for the lifetime of the
/// server; [`Telemetry::shutdown`] flushes and tears them down on graceful exit.
pub struct Telemetry {
    tracer_provider: Option<SdkTracerProvider>,
    meter_provider: Option<SdkMeterProvider>,
    logger_provider: Option<SdkLoggerProvider>,
    /// Prometheus registry backing `/metrics`, present iff the pull endpoint is on.
    pub prometheus: Option<Registry>,
}

impl Telemetry {
    /// Flush and shut down every provider. Errors are logged, not propagated —
    /// shutdown happens on the way out and must not mask the real exit reason.
    pub fn shutdown(&self) {
        if let Some(p) = &self.tracer_provider {
            if let Err(e) = p.shutdown() {
                tracing::warn!(error = ?e, "tracer provider shutdown failed");
            }
        }
        if let Some(p) = &self.meter_provider {
            if let Err(e) = p.shutdown() {
                tracing::warn!(error = ?e, "meter provider shutdown failed");
            }
        }
        if let Some(p) = &self.logger_provider {
            if let Err(e) = p.shutdown() {
                tracing::warn!(error = ?e, "logger provider shutdown failed");
            }
        }
    }
}

/// Build the resource (`service.name`, `service.version`) reported on every signal.
fn resource(cfg: &OtelConfig) -> Resource {
    Resource::builder()
        .with_service_name(cfg.service_name.clone())
        .with_attribute(KeyValue::new(SERVICE_VERSION, cfg.service_version.clone()))
        .build()
}

/// Initialise the SDK + install the global `tracing` subscriber.
///
/// When `OTEL_SDK_DISABLED=true`, installs a plain stdout subscriber and skips
/// the SDK entirely (handy for `cargo test` / minimal local runs).
pub fn init(cfg: &OtelConfig) -> Result<Telemetry> {
    if cfg.sdk_disabled {
        install_stdout_only(cfg);
        tracing::info!("OTEL_SDK_DISABLED=true — telemetry SDK off, stdout logging only");
        return Ok(Telemetry {
            tracer_provider: None,
            meter_provider: None,
            logger_provider: None,
            prometheus: None,
        });
    }

    // W3C trace-context propagation, so `traceparent` headers join distributed
    // traces and propagate into outgoing calls.
    opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());

    let resource = resource(cfg);
    let exporting = cfg.otlp_endpoint.is_some();

    // --- Traces. Provider always built (in-process spans drive sampling);
    // the OTLP batch exporter is attached only when an endpoint is configured.
    let mut tracer_builder = SdkTracerProvider::builder()
        .with_resource(resource.clone())
        .with_sampler(Sampler::ParentBased(Box::new(Sampler::AlwaysOn)));
    if let Some(endpoint) = &cfg.otlp_endpoint {
        let exporter = build_or_fail(
            cfg,
            "OTLP span exporter",
            SpanExporter::builder()
                .with_tonic()
                .with_endpoint(endpoint.clone())
                .build(),
        )?;
        if let Some(exporter) = exporter {
            tracer_builder = tracer_builder.with_batch_exporter(exporter);
        }
    }
    let tracer_provider = tracer_builder.build();
    opentelemetry::global::set_tracer_provider(tracer_provider.clone());
    let otel_trace_layer = tracing_opentelemetry::layer()
        .with_tracer(tracer_provider.tracer(cfg.service_name.clone()));

    // --- Metrics. Prometheus pull (always, when enabled) + OTLP push (when an
    // endpoint is set). One instrument set, dual export (DES-004 §9 "Metrics").
    let mut meter_builder = SdkMeterProvider::builder().with_resource(resource.clone());
    let prometheus = if cfg.prometheus_enabled {
        let registry = Registry::new();
        let reader = opentelemetry_prometheus::exporter()
            .with_registry(registry.clone())
            .build()
            .context("building Prometheus exporter")?;
        meter_builder = meter_builder.with_reader(reader);
        Some(registry)
    } else {
        None
    };
    if let Some(endpoint) = &cfg.otlp_endpoint {
        let exporter = build_or_fail(
            cfg,
            "OTLP metric exporter",
            MetricExporter::builder()
                .with_tonic()
                .with_endpoint(endpoint.clone())
                .build(),
        )?;
        if let Some(exporter) = exporter {
            let reader = PeriodicReader::builder(exporter)
                .with_interval(cfg.metric_export_interval())
                .build();
            meter_builder = meter_builder.with_reader(reader);
        }
    }
    let meter_provider = meter_builder.build();
    opentelemetry::global::set_meter_provider(meter_provider.clone());

    // --- Logs. `tracing` events bridge to the OTLP logs signal (attached to
    // the active span context), only when an endpoint is configured.
    let (logger_provider, otlp_log_layer) = if let Some(endpoint) = &cfg.otlp_endpoint {
        let exporter = build_or_fail(
            cfg,
            "OTLP log exporter",
            LogExporter::builder()
                .with_tonic()
                .with_endpoint(endpoint.clone())
                .build(),
        )?;
        match exporter {
            Some(exporter) => {
                let provider = SdkLoggerProvider::builder()
                    .with_resource(resource.clone())
                    .with_batch_exporter(exporter)
                    .build();
                let layer = OpenTelemetryTracingBridge::new(&provider)
                    .with_filter(EnvFilter::new(&cfg.otlp_log_level));
                (Some(provider), Some(layer))
            }
            None => (None, None),
        }
    } else {
        (None, None)
    };

    // stdout sink — JSON, threshold from `OTEL_LOG_LEVEL` (RUST_LOG overrides).
    let stdout_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&cfg.stdout_log_level));
    let fmt_layer = tracing_subscriber::fmt::layer()
        .json()
        .with_filter(stdout_filter);

    tracing_subscriber::registry()
        .with(fmt_layer)
        .with(otel_trace_layer)
        .with(otlp_log_layer)
        .try_init()
        .context("installing global tracing subscriber")?;

    tracing::info!(
        service = %cfg.service_name,
        version = %cfg.service_version,
        otlp = exporting,
        prometheus = cfg.prometheus_enabled,
        "telemetry initialised"
    );

    Ok(Telemetry {
        tracer_provider: Some(tracer_provider),
        meter_provider: Some(meter_provider),
        logger_provider,
        prometheus,
    })
}

/// Minimal stdout-only subscriber used when the SDK is disabled.
fn install_stdout_only(cfg: &OtelConfig) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&cfg.stdout_log_level));
    let _ = tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().json().with_filter(filter))
        .try_init();
}

/// Apply the fail-fast policy to an exporter build. On error: bail when
/// `fail_on_init_error` (default), else log and return `Ok(None)` so the rest
/// of the SDK still comes up degraded.
fn build_or_fail<T, E>(cfg: &OtelConfig, what: &str, result: Result<T, E>) -> Result<Option<T>>
where
    E: std::fmt::Display,
{
    match result {
        Ok(v) => Ok(Some(v)),
        Err(e) if cfg.fail_on_init_error => Err(anyhow::anyhow!("{what} init failed: {e}")),
        Err(e) => {
            tracing::warn!(error = %e, "{what} init failed — continuing degraded (BMS_OTEL_FAIL_ON_INIT_ERROR=false)");
            Ok(None)
        }
    }
}
