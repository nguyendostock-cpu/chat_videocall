//! Top-level Axum router assembly with `real_ip`, request-id, route-scoped body cap (`SEC-G2-M01`)
//! & tracing layers (`WP-09`, `WP-24`).

use axum::Router;
use axum::body::HttpBody as _;
use axum::extract::DefaultBodyLimit;
use axum::http::header::CONTENT_LENGTH;
use axum::http::{HeaderValue, Method};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use tower_http::trace::TraceLayer;

use chat_common::error::AppError;

use crate::middleware::auth_jwt::{HttpError, RequestId, X_REQUEST_ID_HEADER};
use crate::middleware::real_ip_middleware;
use crate::state::AppState;

use super::routes_ops::{metrics_ops_router, public_ops_router};
use super::routes_v1::v1_and_ws_router;

/// Default maximum JSON REST request body size (`64 KiB`, `SEC-G2-M01` / `CWE-770`).
pub const DEFAULT_JSON_BODY_BYTES: usize = 64 * 1024;

/// Maximum HTTP request body size (26 MiB) reserved exclusively for `upload-stream`.
pub const MAX_HTTP_BODY_BYTES: usize = 26 * 1024 * 1024;

/// Builds the public HTTP/2 + Binary WebSocket router (`/healthz`, `/readyz`, `/v1/ws`, `/ws`,
/// and all `/api/v1/*` domain routes). Intentionally excludes `/metrics`.
pub fn build_http_router(state: AppState) -> Router {
    let trusted_proxies = state.trusted_proxies.clone();
    Router::new()
        .merge(public_ops_router::<AppState>())
        .merge(v1_and_ws_router::<AppState>())
        .route_layer(middleware::from_fn(enforce_route_body_limit))
        .layer(DefaultBodyLimit::max(DEFAULT_JSON_BODY_BYTES))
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

async fn enforce_route_body_limit(req: axum::extract::Request, next: Next) -> Response {
    let limit = effective_body_limit(req.method(), req.uri().path());
    let req_id = req
        .extensions()
        .get::<RequestId>()
        .cloned()
        .unwrap_or_else(|| RequestId::from_headers(req.headers()));

    if let Some(err) = check_request_body_limit(&req, limit) {
        return HttpError::with_request_id(err, req_id.0).into_response();
    }
    next.run(req).await
}

fn effective_body_limit(method: &Method, path: &str) -> usize {
    let is_upload_stream = *method == Method::PUT
        && path
            .strip_prefix("/api/v1/media/")
            .and_then(|rest| rest.strip_suffix("/upload-stream"))
            .is_some_and(|media_id| !media_id.is_empty() && !media_id.contains('/'));
    if is_upload_stream {
        MAX_HTTP_BODY_BYTES
    } else {
        DEFAULT_JSON_BODY_BYTES
    }
}

fn check_request_body_limit(req: &axum::extract::Request, limit: usize) -> Option<AppError> {
    let limit_u64 = u64::try_from(limit).unwrap_or(u64::MAX);
    if let Some(raw_cl) = req.headers().get(CONTENT_LENGTH) {
        let Ok(cl_str) = raw_cl.to_str() else {
            return Some(AppError::InvalidInput {
                message: "invalid Content-Length header".to_owned(),
            });
        };
        let Ok(cl_bytes) = cl_str.trim().parse::<u64>() else {
            return Some(AppError::InvalidInput {
                message: "invalid Content-Length header".to_owned(),
            });
        };
        if cl_bytes > limit_u64 {
            return Some(AppError::PayloadTooLarge {
                message: format!("request Content-Length exceeds {limit} byte limit"),
            });
        }
    }
    if req.body().size_hint().lower() > limit_u64 {
        return Some(AppError::PayloadTooLarge {
            message: format!("request body exceeds {limit} byte limit"),
        });
    }
    None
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
