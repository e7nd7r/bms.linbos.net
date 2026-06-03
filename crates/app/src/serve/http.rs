//! axum front door: router, the public ops endpoints, and the middleware stack
//! (DES-004 §1 + §16). One router, one port.
//!
//! Middleware order (outer → inner on the request path):
//! 1. `SetRequestIdLayer` — mint a ULID `x-request-id` if absent.
//! 2. `TraceLayer` — open the per-request root span (OTel HTTP semconv-ish).
//! 3. `extract_traceparent` — join an upstream W3C trace if `traceparent` present.
//! 4. `PropagateRequestIdLayer` — echo `x-request-id` on the response.
//! 5. `auth_handoff` — **F1 stub**: stash the bearer token, no verification yet
//!    (the DES-007 provider registry lands in EPIC002-F2).

use async_graphql::http::GraphiQLSource;
use async_graphql_axum::{GraphQLRequest, GraphQLResponse};
use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use opentelemetry::propagation::Extractor;
use prometheus::Encoder;
use tower::ServiceBuilder;
use tower_http::request_id::{
    MakeRequestId, PropagateRequestIdLayer, RequestId, SetRequestIdLayer,
};
use tower_http::trace::TraceLayer;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use super::state::AppState;

/// Build the application router with its middleware stack.
pub fn router(state: AppState) -> Router {
    let middleware = ServiceBuilder::new()
        .layer(SetRequestIdLayer::x_request_id(MakeUlidRequestId))
        .layer(TraceLayer::new_for_http().make_span_with(make_request_span))
        .layer(axum::middleware::from_fn(extract_traceparent))
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(axum::middleware::from_fn(auth_handoff));

    Router::new()
        .route("/graphql", post(graphql_handler).get(graphiql))
        .route("/health", get(health))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        .layer(middleware)
        .with_state(state)
}

// --- GraphQL ---------------------------------------------------------------

async fn graphql_handler(State(state): State<AppState>, req: GraphQLRequest) -> GraphQLResponse {
    state.schema.execute(req.into_inner()).await.into()
}

/// GraphiQL playground (dev convenience; the UI, not a query transport).
async fn graphiql() -> Html<String> {
    Html(GraphiQLSource::build().endpoint("/graphql").finish())
}

// --- Ops endpoints ---------------------------------------------------------

/// Liveness — 200 as long as the process is up.
async fn health() -> &'static str {
    "ok"
}

/// Readiness — 200 iff Neo4j is reachable. (S3 readiness lands with media, F4.)
async fn readyz(State(state): State<AppState>) -> Response {
    match state.graph.run(neo4rs::query("RETURN 1")).await {
        Ok(()) => (StatusCode::OK, "ready").into_response(),
        Err(e) => {
            tracing::warn!(error = %e, "readyz: neo4j unreachable");
            (StatusCode::SERVICE_UNAVAILABLE, "neo4j unreachable").into_response()
        }
    }
}

/// Prometheus scrape endpoint (text exposition format).
async fn metrics(State(state): State<AppState>) -> Response {
    let Some(registry) = state.prometheus.as_ref() else {
        return (StatusCode::NOT_FOUND, "metrics disabled").into_response();
    };
    let encoder = prometheus::TextEncoder::new();
    let mut buf = Vec::new();
    if let Err(e) = encoder.encode(&registry.gather(), &mut buf) {
        tracing::error!(error = %e, "failed to encode prometheus metrics");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    ([(CONTENT_TYPE, encoder.format_type())], buf).into_response()
}

// --- Middleware ------------------------------------------------------------

/// Generates a ULID `x-request-id` for requests that don't carry one.
#[derive(Clone, Default)]
struct MakeUlidRequestId;

impl MakeRequestId for MakeUlidRequestId {
    fn make_request_id<B>(&mut self, _request: &Request<B>) -> Option<RequestId> {
        HeaderValue::from_str(&ulid::Ulid::new().to_string())
            .ok()
            .map(RequestId::new)
    }
}

/// The per-request root span. `x-request-id` is already set by the outer layer,
/// so it is readable here and mirrored onto the span as `bms.request_id`.
fn make_request_span(req: &Request) -> tracing::Span {
    let request_id = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    tracing::info_span!(
        "http.request",
        otel.name = %format!("{} {}", req.method(), req.uri().path()),
        http.request.method = %req.method(),
        url.path = %req.uri().path(),
        bms.request_id = %request_id,
    )
}

/// Join an upstream distributed trace when a W3C `traceparent` header is present
/// by setting the extracted context as the parent of the current request span.
async fn extract_traceparent(req: Request, next: Next) -> Response {
    let parent = opentelemetry::global::get_text_map_propagator(|prop| {
        prop.extract(&HeaderMapExtractor(req.headers()))
    });
    // Fails only when the current span isn't OTel-tracked (e.g. SDK disabled);
    // harmless, so log at debug rather than propagate.
    if let Err(e) = tracing::Span::current().set_parent(parent) {
        tracing::debug!(error = %e, "could not attach upstream trace context");
    }
    next.run(req).await
}

/// **F1 stub.** Extract the bearer token (if any) into a request extension; do
/// not verify it. The DES-007 provider registry + role guards land in F2 — until
/// then every endpoint is open. Wired now so the handoff point exists.
async fn auth_handoff(mut req: Request, next: Next) -> Response {
    if let Some(token) = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::to_owned)
    {
        req.extensions_mut().insert(BearerToken(token));
    }
    next.run(req).await
}

/// Unverified bearer token stashed by [`auth_handoff`]. Consumed by the F2 auth
/// layer (DES-007); inert in F1.
#[derive(Clone)]
#[allow(dead_code)]
struct BearerToken(String);

/// Adapts an `http::HeaderMap` to the OTel propagation `Extractor` trait
/// (avoids pulling in `opentelemetry-http` for one small impl).
struct HeaderMapExtractor<'a>(&'a HeaderMap);

impl Extractor for HeaderMapExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|v| v.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(|k| k.as_str()).collect()
    }
}
