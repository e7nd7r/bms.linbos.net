//! axum front door: router, the public ops endpoints, and the middleware stack
//! (DES-004 §1 + §16). One router, one port.
//!
//! Middleware order (outer → inner on the request path):
//! 1. `SetRequestIdLayer` — mint a ULID `x-request-id` if absent.
//! 2. `TraceLayer` — open the per-request root span (OTel HTTP semconv-ish).
//! 3. `extract_traceparent` — join an upstream W3C trace if `traceparent` present.
//! 4. `PropagateRequestIdLayer` — echo `x-request-id` on the response.
//! 5. `authenticate` — resolve the bearer token via the [`Authenticator`] and,
//!    on success, attach an [`AuthContext`] to the request (DES-007). F2-01's
//!    authenticator denies all, so this never populates a context yet; GraphQL
//!    field guards and REST `require_role` enforce per-operation from there.

use async_graphql::http::GraphiQLSource;
use async_graphql_axum::{GraphQLRequest, GraphQLResponse};
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use bms_core::api::auth::{check_role, codes, AuthContext, AuthOutcome, AuthRejection};
use bms_core::auth::provider::AuthError;
use bms_core::domain::user::Role;
use bms_core::repositories::user::UserRepo;
use chrono::{DateTime, Utc};
use opentelemetry::propagation::Extractor;
use prometheus::Encoder;
use serde::{Deserialize, Serialize};
use tower::ServiceBuilder;
use tower_http::request_id::{
    MakeRequestId, PropagateRequestIdLayer, RequestId, SetRequestIdLayer,
};
use tower_http::trace::TraceLayer;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use super::media;
use super::state::AppState;

/// Build the application router with its middleware stack.
pub fn router(state: AppState) -> Router {
    let middleware = ServiceBuilder::new()
        .layer(SetRequestIdLayer::x_request_id(MakeUlidRequestId))
        .layer(TraceLayer::new_for_http().make_span_with(make_request_span))
        .layer(axum::middleware::from_fn(extract_traceparent))
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            authenticate,
        ));

    // Image uploads run large; raise the body cap from axum's 2 MiB default to
    // the configured media limit (+ multipart overhead). Applied only to the
    // upload route so other endpoints keep the tight default.
    let upload_body_limit = state.media_max_upload_bytes.saturating_add(1 << 20) as usize;

    Router::new()
        .route("/graphql", post(graphql_handler).get(graphiql))
        .route("/v1/auth/login", post(login))
        .route("/v1/auth/local/jwks", get(local_jwks))
        // Media byte-serving (VIEWER+) + upload (EDITOR+) — DES-008.
        .route(
            "/v1/media/{media_id}",
            get(media::serve_original).route_layer(axum::middleware::from_fn(require_viewer)),
        )
        .route(
            "/v1/media/{media_id}/{size}",
            get(media::serve_rendition).route_layer(axum::middleware::from_fn(require_viewer)),
        )
        .route(
            "/v1/media",
            post(media::upload)
                .layer(DefaultBodyLimit::max(upload_body_limit))
                .route_layer(axum::middleware::from_fn(require_editor)),
        )
        .route("/health", get(health))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        .layer(middleware)
        .with_state(state)
}

// --- GraphQL ---------------------------------------------------------------

/// Forward the request-scoped [`AuthContext`] (set by [`authenticate`]) into the
/// GraphQL execution so field guards and resolvers can read it.
async fn graphql_handler(
    State(state): State<AppState>,
    auth: Option<Extension<AuthContext>>,
    rejection: Option<Extension<AuthRejection>>,
    req: GraphQLRequest,
) -> GraphQLResponse {
    let mut request = req.into_inner();
    if let Some(Extension(ctx)) = auth {
        request = request.data(ctx);
    }
    // A valid-but-unusable token: forward the precise code so field guards can
    // surface USER_DISABLED / USER_NOT_PROVISIONED instead of bare UNAUTHORIZED.
    if let Some(Extension(rej)) = rejection {
        request = request.data(rej);
    }
    // Per-request DataLoaders (DES-004 §8) — no cross-request cache.
    request = bms_core::api::attach_loaders(request, &state.graph);
    request = bms_entomology::api::attach_loaders(request, &state.graph);
    state.schema.execute(request).await.into()
}

/// GraphiQL playground (dev convenience; the UI, not a query transport).
async fn graphiql() -> Html<String> {
    Html(GraphiQLSource::build().endpoint("/graphql").finish())
}

// --- Auth endpoints --------------------------------------------------------

/// `POST /v1/auth/login` request body (DES-007 §POST /v1/auth/login).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginRequest {
    provider_id: String,
    username: String,
    password: String,
}

/// `POST /v1/auth/login` success body.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginResponse {
    token: String,
    expires_at: DateTime<Utc>,
    user: LoginUser,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginUser {
    id: String,
    display_name: String,
    role: String,
}

/// Password login. Dispatches to `registry.by_id(providerId).verify_password`,
/// then issues a BMS-signed session token. Errors are RFC 7807 problems with the
/// DES-007 error codes; wrong-password and unknown-username collapse to the same
/// `401 INVALID_CREDENTIALS` to avoid username enumeration.
async fn login(State(state): State<AppState>, Json(req): Json<LoginRequest>) -> Response {
    // Unknown provider, or one that has no password transport → 400.
    let Some(provider) = state.registry.by_id(&req.provider_id) else {
        return problem(400, codes::INVALID_CREDENTIALS);
    };

    let subject = match provider.verify_password(&req.username, &req.password).await {
        Ok(s) => s,
        Err(AuthError::NotSupported) => return problem(400, codes::INVALID_CREDENTIALS),
        Err(AuthError::LockedOut(until)) => return locked_out(until),
        Err(AuthError::InvalidCredentials) => return problem(401, codes::INVALID_CREDENTIALS),
        Err(e) => {
            tracing::error!(error = %e, "login: provider verification failed");
            return problem(500, "INTERNAL");
        }
    };

    // Verified identity → resolve the `:User` for role + display name. Absent ⇒
    // not provisioned (local users are created explicitly — no auto-provision).
    let user = match UserRepo::new(&state.graph)
        .find_by_provider_subject(provider.id(), &subject.subject)
        .await
    {
        Ok(Some(u)) => u,
        Ok(None) => return problem(403, codes::USER_NOT_PROVISIONED),
        Err(e) => {
            tracing::error!(error = ?e, "login: user lookup failed");
            return problem(500, "INTERNAL");
        }
    };
    if user.status == bms_core::domain::user::UserStatus::Disabled {
        return problem(403, codes::USER_DISABLED);
    }

    let (token, expires_at) = match state.session_keys.issue(&subject.subject, state.token_ttl) {
        Ok(t) => t,
        Err(e) => {
            tracing::error!(error = ?e, "login: issuing session token failed");
            return problem(500, "INTERNAL");
        }
    };

    Json(LoginResponse {
        token,
        expires_at,
        user: LoginUser {
            id: format!("user_{}", user.user_id),
            display_name: user.display_name,
            role: user.role.as_stored().to_string(),
        },
    })
    .into_response()
}

/// `429 LOCKED_OUT` with `Retry-After` (seconds until the lock lifts).
fn locked_out(until: DateTime<Utc>) -> Response {
    let secs = (until - Utc::now()).num_seconds().max(0);
    let mut resp = problem(429, codes::LOCKED_OUT);
    if let Ok(value) = HeaderValue::from_str(&secs.to_string()) {
        resp.headers_mut().insert(RETRY_AFTER, value);
    }
    resp
}

/// `GET /v1/auth/local/jwks` — the local provider's public signing key, so a
/// client (or this server) can verify session tokens via JWKS (DES-007).
async fn local_jwks(State(state): State<AppState>) -> Response {
    Json(state.session_keys.jwks().clone()).into_response()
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

/// Resolve the bearer token via the [`Authenticator`](bms_core::api::auth::Authenticator)
/// and attach the outcome to the request: an [`AuthContext`] when authenticated,
/// an [`AuthRejection`] (precise code) for a valid-but-unusable `:User`, nothing
/// when anonymous. Per-operation guards (GraphQL field guards, REST
/// `require_role`) decide what each means.
async fn authenticate(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let bearer = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::to_owned);
    match state.authenticator.authenticate(bearer.as_deref()).await {
        AuthOutcome::Authenticated(ctx) => {
            req.extensions_mut().insert(ctx);
        }
        AuthOutcome::Rejected(code) => {
            req.extensions_mut().insert(AuthRejection(code));
        }
        AuthOutcome::Anonymous => {}
    }
    next.run(req).await
}

/// REST role guard for `VIEWER`+ routes (DES-007 §Enforcement). Guards media
/// byte-serving (`GET /v1/media/...`).
async fn require_viewer(
    auth: Option<Extension<AuthContext>>,
    req: Request,
    next: Next,
) -> Response {
    enforce_role(Role::Viewer, auth, req, next).await
}

/// REST role guard for `EDITOR`+ routes (DES-007 §Enforcement). Guards media
/// upload (`POST /v1/media`).
async fn require_editor(
    auth: Option<Extension<AuthContext>>,
    req: Request,
    next: Next,
) -> Response {
    enforce_role(Role::Editor, auth, req, next).await
}

/// REST role guard for `ADMIN` routes.
#[allow(dead_code)]
async fn require_admin(auth: Option<Extension<AuthContext>>, req: Request, next: Next) -> Response {
    enforce_role(Role::Admin, auth, req, next).await
}

async fn enforce_role(
    required: Role,
    auth: Option<Extension<AuthContext>>,
    req: Request,
    next: Next,
) -> Response {
    match check_role(auth.as_ref().map(|Extension(c)| c), required) {
        Ok(()) => next.run(req).await,
        Err((status, code)) => problem(status, code),
    }
}

/// RFC 7807 `application/problem+json` response for a REST failure (auth
/// refusal, media errors, …). Shared with the media handlers.
pub(crate) fn problem(status: u16, code: &str) -> Response {
    let body = serde_json::json!({
        "type": "about:blank",
        "title": code,
        "status": status,
        "code": code,
    });
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::FORBIDDEN),
        [(CONTENT_TYPE, "application/problem+json")],
        body.to_string(),
    )
        .into_response()
}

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
