//! Top-level Axum router assembly with `real_ip`, request-id, body cap & tracing layers (`WP-09`).

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::HeaderValue;
use axum::middleware::{self, Next};
use axum::response::Response;
use tower_http::trace::TraceLayer;

use crate::middleware::auth_jwt::{RequestId, X_REQUEST_ID_HEADER};
use crate::middleware::real_ip_middleware;
use crate::state::AppState;

use super::routes_ops::{metrics_ops_router, public_ops_router};
use super::routes_v1::v1_and_ws_router;

/// Maximum HTTP request body size (26 MiB) allowing 25 MiB `LocalFsStorage` uploads + framing.
pub const MAX_HTTP_BODY_BYTES: usize = 26 * 1024 * 1024;

/// Builds the public HTTP/2 + Binary WebSocket router (`/healthz`, `/readyz`, `/v1/ws`, `/ws`,
/// and all `/api/v1/*` domain routes). Intentionally excludes `/metrics`.
pub fn build_http_router(state: AppState) -> Router {
    let trusted_proxies = state.trusted_proxies.clone();
    Router::new()
        .merge(public_ops_router::<AppState>())
        .merge(v1_and_ws_router::<AppState>())
        .layer(DefaultBodyLimit::max(MAX_HTTP_BODY_BYTES))
        .layer(middleware::from_fn(request_id_middleware))
        .layer(middleware::from_fn_with_state(
            trusted_proxies,
            real_ip_middleware,
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Builds the internal loopback-only metrics router (`/metrics` on `127.0.0.1:9091`).
pub fn build_metrics_router(state: AppState) -> Router {
    metrics_ops_router::<AppState>().with_state(state)
}

async fn request_id_middleware(mut req: axum::extract::Request, next: Next) -> Response {
    let req_id = RequestId::from_headers(req.headers());
    req.extensions_mut().insert(req_id.clone());
    let mut response = next.run(req).await;
    if !response.headers().contains_key(&X_REQUEST_ID_HEADER)
        && let Ok(val) = HeaderValue::from_str(&req_id.0)
    {
        response
            .headers_mut()
            .insert(X_REQUEST_ID_HEADER.clone(), val);
    }
    response
}
