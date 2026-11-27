//! Shared state and router wiring for `/api/v1/media/*` (`WP-06`, `US-012`, `G1-D2`).

mod complete_handlers;
mod download_handlers;
mod presign_handlers;
mod stream_handlers;
mod stream_io;

use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, FromRef};
use axum::routing::{get, post, put};
use sqlx::PgPool;

use chat_common::clock::Clock;
use chat_common::config::RuntimeConfigStore;
use chat_common::storage::{LocalFsStorage, ObjectStorage};
use chat_sync_engine::ttl_gc::DiskUsageProbe;

use crate::circuit_breaker::CircuitBreaker;
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;

use super::repo::{MediaRepository, PgMediaRepository};

pub use complete_handlers::complete_upload;
pub use download_handlers::get_download_url;
pub use presign_handlers::presign_upload;
pub use stream_handlers::{download_stream, upload_stream};

/// Shared state for `/api/v1/media/*` routes ready for `WP-09` wiring.
#[derive(Debug, Clone)]
pub struct MediaState {
    pub repo: Arc<dyn MediaRepository>,
    pub storage: Arc<dyn ObjectStorage>,
    pub local_fs: Option<Arc<LocalFsStorage>>,
    pub storage_breaker: Arc<CircuitBreaker>,
    pub config_store: Arc<RuntimeConfigStore>,
    pub rate_limiter: Arc<RateLimitState>,
    pub disk_probe: Arc<dyn DiskUsageProbe>,
    pub clock: Arc<dyn Clock>,
    pub public_base_url: String,
}

impl MediaState {
    /// Creates production [`MediaState`] backed by `PostgreSQL` and an [`ObjectStorage`] adapter.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn from_pg(
        pool: PgPool,
        storage: Arc<dyn ObjectStorage>,
        local_fs: Option<Arc<LocalFsStorage>>,
        storage_breaker: Arc<CircuitBreaker>,
        config_store: Arc<RuntimeConfigStore>,
        rate_limiter: Arc<RateLimitState>,
        disk_probe: Arc<dyn DiskUsageProbe>,
        clock: Arc<dyn Clock>,
        public_base_url: impl Into<String>,
    ) -> Self {
        Self {
            repo: Arc::new(PgMediaRepository::new(pool)),
            storage,
            local_fs,
            storage_breaker,
            config_store,
            rate_limiter,
            disk_probe,
            clock,
            public_base_url: public_base_url.into().trim_end_matches('/').to_owned(),
        }
    }
}

/// Dedicated body cap (26 MiB) for `PUT /api/v1/media/{media_id}/upload-stream` (`SEC-G2-M01`).
const MAX_UPLOAD_STREAM_BODY_BYTES: usize = 26 * 1024 * 1024;

/// Mounts `/api/v1/media/*` Presigned URL & `LocalFsStorage` streaming routes.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    MediaState: FromRef<S>,
    AuthJwtState: FromRef<S>,
{
    Router::new()
        .route("/api/v1/media/presign-upload", post(presign_upload))
        .route("/api/v1/media/{media_id}/complete", post(complete_upload))
        .route(
            "/api/v1/media/{media_id}/download-url",
            get(get_download_url),
        )
        .route(
            "/api/v1/media/{media_id}/upload-stream",
            put(upload_stream).layer(DefaultBodyLimit::max(MAX_UPLOAD_STREAM_BODY_BYTES)),
        )
        .route("/api/v1/media/{media_id}/stream", get(download_stream))
}
