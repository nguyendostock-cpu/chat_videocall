//! S3/R2 Presigned URL & `LocalFsStorage` streaming media routes (`WP-06`, `US-012`, `G1-D2`,
//! `HRK-G2-01`, `gate-2-critique.md` §5 #2).
//!
//! Security & resource invariants enforced:
//! - `POST /api/v1/media/presign-upload`: validates size (`<= 25 MiB` `MESSAGE`, `<= 5 MiB` `AVATAR`),
//!   image dimensions (`<= 8192x8192`), thumbnail (`<= 512 KiB`), room RBAC, and executes
//!   **Atomic Quota Reservation** (`<= 100 MiB/day/user`, `429 QUOTA_EXCEEDED`).
//! - **Quota Policy (`gate-2-critique.md` §5 #2)**: keeps reserved daily quota on abandoned uploads
//!   and `4xx` Magic Bytes spoofing rejections; refunds reserved quota ONLY on internal `5xx`
//!   server/storage failures.
//! - `POST /api/v1/media/{id}/complete`: idempotent (`READY` -> `200 OK`), verifies uploader, runs
//!   `HEAD` + `Range 0..=8191` Magic Bytes (`infer`) for BOTH `object_key` and `thumbnail_object_key`
//!   (thumbnail strictly `image/jpeg | image/png | image/webp` and `<= 512 KiB`), rejecting SVG/HTML/
//!   executables and deleting BOTH objects on any validation failure.
//! - `GET /api/v1/media/{id}/download-url`: room RBAC + `410 MEDIA_EXPIRED` + `SigV4` `presign_get`
//!   signing ONLY `response-content-disposition` & `response-content-type` (never `X-Content-Type-Options`).
//! - `PUT /api/v1/media/{id}/upload-stream` & `GET /api/v1/media/{id}/stream`: `LocalFsStorage`
//!   streaming strictly in `<= 64 KiB` chunks with `X-Content-Type-Options: nosniff` & `Range`.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Body;
use axum::extract::{FromRef, Path, Query, State};
use axum::http::header::{
    ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use bytes::Bytes;
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use futures_util::StreamExt as _;
use futures_util::stream;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use tokio::fs;
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _, SeekFrom};
use tokio::sync::Mutex;
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::config::{MAX_ATTACHMENT_BYTES, MAX_DAILY_MEDIA_QUOTA_BYTES, RuntimeConfigStore};
use chat_common::error::AppError;
use chat_common::storage::{
    DEFAULT_PRESIGN_TTL_SECS, LocalFsStorage, ObjectStorage, PresignedDownloadRequest,
    PresignedUploadRequest, StorageBackendKind, build_content_disposition,
};
use chat_sync_engine::ttl_gc::{DiskUsageProbe, NoopDiskUsageProbe};

use crate::circuit_breaker::CircuitBreaker;
use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};

/// Maximum avatar size in bytes (5 MiB, `database-design.md` §1.4).
pub const MAX_AVATAR_BYTES: u64 = 5_242_880;
/// Maximum thumbnail size in bytes (512 KiB, `HRK-G2-01`).
pub const MAX_THUMBNAIL_BYTES: u64 = 524_288;
/// Maximum allowed image width/height (anti Image Decompression Bomb).
pub const MAX_IMAGE_DIMENSION: u32 = 8_192;
/// Magic Bytes peek upper bound (`Range: bytes=0-8191`, `8 KiB`).
pub const MAGIC_BYTES_RANGE_END: u64 = 8_191;
/// Hard streaming buffer chunk size for `LocalFsStorage` (`<= 64 KiB`, `ADR-003`).
pub const LOCAL_STREAM_CHUNK_BYTES: usize = 64 * 1024;
/// Disk utilization ceiling (`50%` SSD) above which `LocalFsStorage` refuses new uploads.
pub const MAX_LOCAL_DISK_USAGE_PCT: f64 = 50.0;

static X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");

/// SQL: Atomic daily quota reservation (`<= 100 MiB/day/user`, `HRK-G2-01`).
pub const SQL_RESERVE_DAILY_MEDIA_QUOTA: &str = "\
INSERT INTO user_media_quotas (user_id, quota_date, used_bytes, updated_at) \
VALUES ($1, $2, $3, $4) \
ON CONFLICT (user_id, quota_date) \
DO UPDATE SET \
    used_bytes = user_media_quotas.used_bytes + EXCLUDED.used_bytes, \
    updated_at = EXCLUDED.updated_at \
WHERE user_media_quotas.used_bytes + EXCLUDED.used_bytes <= 104857600 \
RETURNING used_bytes";

/// SQL: Refund daily media quota strictly on internal `5xx` server/storage failures (`gate-2-critique.md` §5 #2).
pub const SQL_REFUND_DAILY_MEDIA_QUOTA: &str = "\
UPDATE user_media_quotas \
SET used_bytes = GREATEST(0, used_bytes - $3), \
    updated_at = $4 \
WHERE user_id = $1 AND quota_date = $2";

/// Media usage scope matching `chk_media_objects_scope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MediaUsageScope {
    Message,
    Avatar,
}

impl MediaUsageScope {
    /// Canonical database string (`MESSAGE` | `AVATAR`).
    #[must_use]
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Message => "MESSAGE",
            Self::Avatar => "AVATAR",
        }
    }

    /// Parses from database `media_objects.usage_scope`.
    pub fn from_db_str(raw: &str) -> Result<Self, AppError> {
        match raw {
            "MESSAGE" => Ok(Self::Message),
            "AVATAR" => Ok(Self::Avatar),
            _ => Err(AppError::InvalidInput {
                message: format!("unsupported usage_scope: {raw}"),
            }),
        }
    }
}

/// Media kind matching `chk_media_objects_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MediaKindDto {
    Image,
    Video,
    Audio,
    File,
}

impl MediaKindDto {
    /// Canonical database string (`IMAGE` | `VIDEO` | `AUDIO` | `FILE`).
    #[must_use]
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Image => "IMAGE",
            Self::Video => "VIDEO",
            Self::Audio => "AUDIO",
            Self::File => "FILE",
        }
    }

    /// Parses from database `media_objects.media_kind`.
    pub fn from_db_str(raw: &str) -> Result<Self, AppError> {
        match raw {
            "IMAGE" => Ok(Self::Image),
            "VIDEO" => Ok(Self::Video),
            "AUDIO" => Ok(Self::Audio),
            "FILE" => Ok(Self::File),
            _ => Err(AppError::InvalidInput {
                message: format!("unsupported media_kind: {raw}"),
            }),
        }
    }
}

/// Request payload for `POST /api/v1/media/presign-upload`.
#[derive(Debug, Clone, Deserialize)]
pub struct PresignUploadRequest {
    pub usage_scope: MediaUsageScope,
    pub conversation_id: Option<Uuid>,
    pub file_name: String,
    pub declared_size_bytes: u64,
    pub media_kind: MediaKindDto,
    pub sha256_hex: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    #[serde(default)]
    pub has_thumbnail: bool,
    pub thumbnail_size_bytes: Option<u64>,
    pub thumbnail_sha256_hex: Option<String>,
}

/// Response payload for `POST /api/v1/media/presign-upload`.
#[derive(Debug, Clone, Serialize)]
pub struct PresignUploadResponse {
    pub media_id: Uuid,
    pub storage_backend: String,
    pub upload_method: String,
    pub upload_url: String,
    pub required_headers: BTreeMap<String, String>,
    pub thumbnail_upload_url: Option<String>,
    pub thumbnail_required_headers: Option<BTreeMap<String, String>>,
    pub expires_at: DateTime<Utc>,
}

/// Response payload for `POST /api/v1/media/{media_id}/complete`.
#[derive(Debug, Clone, Serialize)]
pub struct CompleteUploadResponse {
    pub media_id: Uuid,
    pub status: String,
    pub detected_mime: String,
    pub actual_size_bytes: u64,
    pub expires_at: Option<DateTime<Utc>>,
}

/// Response payload for `GET /api/v1/media/{media_id}/download-url`.
#[derive(Debug, Clone, Serialize)]
pub struct DownloadUrlResponse {
    pub download_url: String,
    pub thumbnail_download_url: Option<String>,
    pub detected_mime: String,
    pub file_name: String,
    pub actual_size_bytes: u64,
    pub expires_at: Option<DateTime<Utc>>,
}

/// Optional stream part query (`?part=main` or `?part=thumbnail`) for `LocalFsStorage` endpoints.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StreamPartQuery {
    pub part: Option<String>,
}

/// Persisted `media_objects` metadata record.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct MediaObjectRecord {
    pub id: Uuid,
    pub usage_scope: String,
    pub conversation_id: Option<Uuid>,
    pub uploader_id: Uuid,
    pub storage_backend: String,
    pub object_key: String,
    pub thumbnail_object_key: Option<String>,
    pub file_name: String,
    pub declared_size_bytes: i64,
    pub actual_size_bytes: Option<i64>,
    pub detected_mime: Option<String>,
    pub sha256_hex: Option<String>,
    pub media_kind: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub status: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

impl MediaObjectRecord {
    /// Collects primary `object_key` and optional `thumbnail_object_key`.
    #[must_use]
    pub fn all_object_keys(&self) -> Vec<String> {
        let mut keys = Vec::with_capacity(2);
        keys.push(self.object_key.clone());
        if let Some(ref thumb) = self.thumbnail_object_key {
            keys.push(thumb.clone());
        }
        keys
    }
}

/// Parameters for inserting a new `status = 'UPLOADING'` row in `media_objects`.
#[derive(Debug, Clone)]
pub struct NewMediaObject {
    pub id: Uuid,
    pub usage_scope: MediaUsageScope,
    pub conversation_id: Option<Uuid>,
    pub uploader_id: Uuid,
    pub storage_backend: StorageBackendKind,
    pub object_key: String,
    pub thumbnail_object_key: Option<String>,
    pub file_name: String,
    pub declared_size_bytes: u64,
    pub sha256_hex: String,
    pub media_kind: MediaKindDto,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Persistence boundary for `/api/v1/media/*`.
#[async_trait]
pub trait MediaRepository: Send + Sync + fmt::Debug {
    /// Returns the caller's role in `conversation_id` if they are a member, else `None`.
    async fn member_role(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<String>, AppError>;

    /// Atomically reserves `bytes` in `user_media_quotas` (`<= 100 MiB/day`).
    /// Returns `Ok(Some(new_used_bytes))` on success, `Ok(None)` when daily cap would be exceeded.
    async fn reserve_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<Option<u64>, AppError>;

    /// Refunds previously reserved quota strictly on internal `5xx` server/storage errors.
    async fn refund_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;

    /// Inserts a new `status = 'UPLOADING'` row into `media_objects`.
    async fn insert_media_object(&self, obj: &NewMediaObject) -> Result<(), AppError>;

    /// Fetches a `media_objects` row by ID.
    async fn get_media_object(&self, media_id: Uuid)
    -> Result<Option<MediaObjectRecord>, AppError>;

    /// Transitions a `media_objects` row to `status = 'READY'`.
    async fn mark_ready(
        &self,
        media_id: Uuid,
        detected_mime: &str,
        actual_size_bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError>;

    /// Marks a `media_objects` row as `status = 'REVOKED'` (invalid/spoofed upload).
    async fn mark_revoked(&self, media_id: Uuid, now: DateTime<Utc>) -> Result<(), AppError>;
}

/// `PostgreSQL` 18 implementation of [`MediaRepository`].
#[derive(Debug, Clone)]
pub struct PgMediaRepository {
    pool: PgPool,
}

impl PgMediaRepository {
    /// Creates a new `PostgreSQL` media repository.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl MediaRepository for PgMediaRepository {
    async fn member_role(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<String>, AppError> {
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT role FROM conversation_members WHERE conversation_id = $1 AND user_id = $2",
        )
        .bind(conversation_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(row.map(|(role,)| role))
    }

    async fn reserve_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<Option<u64>, AppError> {
        if bytes > MAX_DAILY_MEDIA_QUOTA_BYTES {
            return Ok(None);
        }
        let bytes_i64 = i64::try_from(bytes).map_err(|_| AppError::InvalidInput {
            message: "quota bytes overflow".to_owned(),
        })?;
        let row: Option<(i64,)> = sqlx::query_as(SQL_RESERVE_DAILY_MEDIA_QUOTA)
            .bind(user_id)
            .bind(quota_date)
            .bind(bytes_i64)
            .bind(now)
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(row.and_then(|(used,)| u64::try_from(used).ok()))
    }

    async fn refund_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let bytes_i64 = i64::try_from(bytes).unwrap_or(i64::MAX);
        sqlx::query(SQL_REFUND_DAILY_MEDIA_QUOTA)
            .bind(user_id)
            .bind(quota_date)
            .bind(bytes_i64)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(())
    }

    async fn insert_media_object(&self, obj: &NewMediaObject) -> Result<(), AppError> {
        let declared_i64 =
            i64::try_from(obj.declared_size_bytes).map_err(|_| AppError::InvalidInput {
                message: "declared_size_bytes overflow".to_owned(),
            })?;
        let width_i32 = obj.width.and_then(|w| i32::try_from(w).ok());
        let height_i32 = obj.height.and_then(|h| i32::try_from(h).ok());

        sqlx::query(
            "INSERT INTO media_objects ( \
                 id, usage_scope, conversation_id, uploader_id, storage_backend, \
                 object_key, thumbnail_object_key, file_name, declared_size_bytes, \
                 sha256_hex, media_kind, width, height, status, expires_at, created_at \
             ) VALUES ( \
                 $1, $2, $3, $4, $5, \
                 $6, $7, $8, $9, \
                 $10, $11, $12, $13, 'UPLOADING', $14, $15 \
             )",
        )
        .bind(obj.id)
        .bind(obj.usage_scope.as_db_str())
        .bind(obj.conversation_id)
        .bind(obj.uploader_id)
        .bind(obj.storage_backend.as_db_str())
        .bind(&obj.object_key)
        .bind(obj.thumbnail_object_key.as_deref())
        .bind(&obj.file_name)
        .bind(declared_i64)
        .bind(&obj.sha256_hex)
        .bind(obj.media_kind.as_db_str())
        .bind(width_i32)
        .bind(height_i32)
        .bind(obj.expires_at)
        .bind(obj.created_at)
        .execute(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(())
    }

    async fn get_media_object(
        &self,
        media_id: Uuid,
    ) -> Result<Option<MediaObjectRecord>, AppError> {
        sqlx::query_as::<_, MediaObjectRecord>(
            "SELECT id, usage_scope, conversation_id, uploader_id, storage_backend, \
                    object_key, thumbnail_object_key, file_name, declared_size_bytes, \
                    actual_size_bytes, detected_mime, sha256_hex, media_kind, width, height, \
                    status, expires_at, created_at, completed_at \
             FROM media_objects \
             WHERE id = $1",
        )
        .bind(media_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn mark_ready(
        &self,
        media_id: Uuid,
        detected_mime: &str,
        actual_size_bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let actual_i64 = i64::try_from(actual_size_bytes).map_err(|_| AppError::InvalidInput {
            message: "actual_size_bytes overflow".to_owned(),
        })?;
        sqlx::query(
            "UPDATE media_objects \
             SET status = 'READY', detected_mime = $2, actual_size_bytes = $3, completed_at = $4 \
             WHERE id = $1",
        )
        .bind(media_id)
        .bind(detected_mime)
        .bind(actual_i64)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(())
    }

    async fn mark_revoked(&self, media_id: Uuid, now: DateTime<Utc>) -> Result<(), AppError> {
        sqlx::query("UPDATE media_objects SET status = 'REVOKED', deleted_at = $2 WHERE id = $1")
            .bind(media_id)
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(())
    }
}

#[derive(Debug, Default)]
struct InMemoryMediaInner {
    members: HashMap<(Uuid, Uuid), String>,
    quotas: HashMap<(Uuid, NaiveDate), u64>,
    objects: HashMap<Uuid, MediaObjectRecord>,
    fail_next_insert: bool,
}

/// Deterministic thread-safe in-memory [`MediaRepository`] supporting concurrent quota race tests.
#[derive(Debug, Default)]
pub struct InMemoryMediaRepository {
    inner: Mutex<InMemoryMediaInner>,
}

impl InMemoryMediaRepository {
    /// Creates an empty in-memory media repository.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `(conversation_id, user_id)` with RBAC role (`OWNER`/`ADMIN`/`MEMBER`).
    pub async fn add_member(&self, conversation_id: Uuid, user_id: Uuid, role: &str) {
        let mut guard = self.inner.lock().await;
        guard
            .members
            .insert((conversation_id, user_id), role.to_owned());
    }

    /// Returns the currently reserved daily quota bytes for `(user_id, quota_date)`.
    pub async fn quota_used(&self, user_id: Uuid, quota_date: NaiveDate) -> u64 {
        let guard = self.inner.lock().await;
        guard
            .quotas
            .get(&(user_id, quota_date))
            .copied()
            .unwrap_or(0)
    }

    /// Injects a transient DB 5xx failure on the next `insert_media_object` call (for refund tests).
    pub async fn fail_next_insert(&self) {
        let mut guard = self.inner.lock().await;
        guard.fail_next_insert = true;
    }

    /// Forces a media object's status in tests (e.g. `EXPIRED` or `REVOKED`).
    pub async fn set_status(&self, media_id: Uuid, status: &str) {
        let mut guard = self.inner.lock().await;
        if let Some(obj) = guard.objects.get_mut(&media_id) {
            status.clone_into(&mut obj.status);
        }
    }
}

#[async_trait]
impl MediaRepository for InMemoryMediaRepository {
    async fn member_role(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<String>, AppError> {
        let guard = self.inner.lock().await;
        Ok(guard.members.get(&(conversation_id, user_id)).cloned())
    }

    async fn reserve_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        _now: DateTime<Utc>,
    ) -> Result<Option<u64>, AppError> {
        let mut guard = self.inner.lock().await;
        let current = guard
            .quotas
            .get(&(user_id, quota_date))
            .copied()
            .unwrap_or(0);
        let Some(next) = current.checked_add(bytes) else {
            return Ok(None);
        };
        if next > MAX_DAILY_MEDIA_QUOTA_BYTES {
            return Ok(None);
        }
        guard.quotas.insert((user_id, quota_date), next);
        Ok(Some(next))
    }

    async fn refund_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        _now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut guard = self.inner.lock().await;
        if let Some(used) = guard.quotas.get_mut(&(user_id, quota_date)) {
            *used = used.saturating_sub(bytes);
        }
        Ok(())
    }

    async fn insert_media_object(&self, obj: &NewMediaObject) -> Result<(), AppError> {
        let mut guard = self.inner.lock().await;
        if guard.fail_next_insert {
            guard.fail_next_insert = false;
            return Err(AppError::Storage(Box::new(std::io::Error::other(
                "simulated DB 5xx failure",
            ))));
        }
        guard.objects.insert(
            obj.id,
            MediaObjectRecord {
                id: obj.id,
                usage_scope: obj.usage_scope.as_db_str().to_owned(),
                conversation_id: obj.conversation_id,
                uploader_id: obj.uploader_id,
                storage_backend: obj.storage_backend.as_db_str().to_owned(),
                object_key: obj.object_key.clone(),
                thumbnail_object_key: obj.thumbnail_object_key.clone(),
                file_name: obj.file_name.clone(),
                declared_size_bytes: i64::try_from(obj.declared_size_bytes).unwrap_or(0),
                actual_size_bytes: None,
                detected_mime: None,
                sha256_hex: Some(obj.sha256_hex.clone()),
                media_kind: obj.media_kind.as_db_str().to_owned(),
                width: obj.width.and_then(|w| i32::try_from(w).ok()),
                height: obj.height.and_then(|h| i32::try_from(h).ok()),
                status: "UPLOADING".to_owned(),
                expires_at: obj.expires_at,
                created_at: obj.created_at,
                completed_at: None,
            },
        );
        Ok(())
    }

    async fn get_media_object(
        &self,
        media_id: Uuid,
    ) -> Result<Option<MediaObjectRecord>, AppError> {
        let guard = self.inner.lock().await;
        Ok(guard.objects.get(&media_id).cloned())
    }

    async fn mark_ready(
        &self,
        media_id: Uuid,
        detected_mime: &str,
        actual_size_bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut guard = self.inner.lock().await;
        if let Some(obj) = guard.objects.get_mut(&media_id) {
            "READY".clone_into(&mut obj.status);
            obj.detected_mime = Some(detected_mime.to_owned());
            obj.actual_size_bytes = Some(i64::try_from(actual_size_bytes).unwrap_or(0));
            obj.completed_at = Some(now);
        }
        Ok(())
    }

    async fn mark_revoked(&self, media_id: Uuid, _now: DateTime<Utc>) -> Result<(), AppError> {
        let mut guard = self.inner.lock().await;
        if let Some(obj) = guard.objects.get_mut(&media_id) {
            "REVOKED".clone_into(&mut obj.status);
        }
        Ok(())
    }
}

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
            disk_probe: Arc::new(NoopDiskUsageProbe),
            clock,
            public_base_url: public_base_url.into().trim_end_matches('/').to_owned(),
        }
    }
}

/// Generates canonical object keys: `msg/YYYY-MM-DD/<id>` vs `avatar/<owner>/<id>`.
#[must_use]
pub fn build_media_object_keys(
    scope: MediaUsageScope,
    owner_id: Uuid,
    media_id: Uuid,
    date: NaiveDate,
    has_thumbnail: bool,
) -> (String, Option<String>) {
    let base = match scope {
        MediaUsageScope::Message => format!(
            "msg/{:04}-{:02}-{:02}/{media_id}",
            date.year(),
            date.month(),
            date.day()
        ),
        MediaUsageScope::Avatar => format!("avatar/{owner_id}/{media_id}"),
    };
    let thumb = if has_thumbnail {
        Some(format!("{base}_thumb"))
    } else {
        None
    };
    (base, thumb)
}

fn validate_sha256_hex(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::InvalidInput {
            message: "sha256_hex must be a 64-character hexadecimal string".to_owned(),
        });
    }
    Ok(trimmed.to_ascii_lowercase())
}

fn validate_presign_input(req: &PresignUploadRequest) -> Result<(String, String, u64), AppError> {
    let clean_name = req.file_name.trim().to_owned();
    if clean_name.is_empty() || clean_name.chars().count() > 255 {
        return Err(AppError::InvalidInput {
            message: "file_name must be 1..=255 characters".to_owned(),
        });
    }
    let sha256 = validate_sha256_hex(&req.sha256_hex)?;

    if req.declared_size_bytes == 0 {
        return Err(AppError::InvalidInput {
            message: "declared_size_bytes must be >= 1".to_owned(),
        });
    }
    match req.usage_scope {
        MediaUsageScope::Message => {
            if req.conversation_id.is_none() {
                return Err(AppError::InvalidInput {
                    message: "conversation_id is required for MESSAGE uploads".to_owned(),
                });
            }
            if req.declared_size_bytes > MAX_ATTACHMENT_BYTES {
                return Err(AppError::PayloadTooLarge {
                    message: format!("MESSAGE attachment exceeds {MAX_ATTACHMENT_BYTES} bytes"),
                });
            }
        }
        MediaUsageScope::Avatar => {
            if req.media_kind != MediaKindDto::Image {
                return Err(AppError::InvalidInput {
                    message: "AVATAR uploads must use media_kind=IMAGE".to_owned(),
                });
            }
            if req.declared_size_bytes > MAX_AVATAR_BYTES {
                return Err(AppError::PayloadTooLarge {
                    message: format!("AVATAR exceeds maximum {MAX_AVATAR_BYTES} bytes"),
                });
            }
        }
    }

    if req.width.is_some_and(|w| w == 0 || w > MAX_IMAGE_DIMENSION)
        || req
            .height
            .is_some_and(|h| h == 0 || h > MAX_IMAGE_DIMENSION)
    {
        return Err(AppError::InvalidInput {
            message: format!("image dimensions must be within 1..={MAX_IMAGE_DIMENSION}"),
        });
    }

    let thumb_bytes = if req.has_thumbnail {
        let size = req
            .thumbnail_size_bytes
            .ok_or_else(|| AppError::InvalidInput {
                message: "thumbnail_size_bytes is required when has_thumbnail is true".to_owned(),
            })?;
        if size == 0 {
            return Err(AppError::InvalidInput {
                message: "thumbnail_size_bytes must be >= 1".to_owned(),
            });
        }
        if size > MAX_THUMBNAIL_BYTES {
            return Err(AppError::PayloadTooLarge {
                message: format!("thumbnail exceeds maximum {MAX_THUMBNAIL_BYTES} bytes"),
            });
        }
        size
    } else {
        if req.thumbnail_size_bytes.is_some() {
            return Err(AppError::InvalidInput {
                message: "thumbnail_size_bytes must be omitted when has_thumbnail is false"
                    .to_owned(),
            });
        }
        0
    };

    let total_bytes = req
        .declared_size_bytes
        .checked_add(thumb_bytes)
        .ok_or_else(|| AppError::PayloadTooLarge {
            message: "total media size overflow".to_owned(),
        })?;

    Ok((clean_name, sha256, total_bytes))
}

fn contains_dangerous_magic_or_markup(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    // Reject native executables & scripts (ELF, PE/MZ, Mach-O, WASM, Shebang)
    let is_exec = bytes.starts_with(b"\x7fELF")
        || bytes.starts_with(b"MZ")
        || bytes.starts_with(b"\xfe\xed\xfa\xce")
        || bytes.starts_with(b"\xfe\xed\xfa\xcf")
        || bytes.starts_with(b"\xce\xfa\xed\xfe")
        || bytes.starts_with(b"\xcf\xfa\xed\xfe")
        || bytes.starts_with(b"\xca\xfe\xba\xbe")
        || bytes.starts_with(b"\x00asm")
        || bytes.starts_with(b"#!");
    if is_exec {
        return true;
    }

    let peek_len = bytes.len().min(512);
    let prefix = bytes.get(..peek_len).unwrap_or(bytes);
    let lower = String::from_utf8_lossy(prefix).to_ascii_lowercase();
    let trimmed = lower.trim_start_matches([' ', '\t', '\r', '\n', '\u{feff}']);
    trimmed.starts_with("<!doctype html")
        || trimmed.starts_with("<html")
        || trimmed.starts_with("<script")
        || trimmed.starts_with("<svg")
        || trimmed.contains("<svg")
        || trimmed.contains("<script")
}

/// Validates main object Magic Bytes via `infer` and rejects spoofed HTML/SVG/executables.
pub fn validate_main_magic_bytes(
    media_kind: MediaKindDto,
    usage_scope: MediaUsageScope,
    header_bytes: &[u8],
) -> Result<String, AppError> {
    if contains_dangerous_magic_or_markup(header_bytes) {
        return Err(AppError::InvalidInput {
            message: "Rejected unsafe or spoofed file content".to_owned(),
        });
    }

    let inferred = infer::get(header_bytes).map(|kind| kind.mime_type());
    if let Some(mime) = inferred
        && matches!(
            mime,
            "text/html"
                | "image/svg+xml"
                | "application/x-executable"
                | "application/x-elf"
                | "application/x-sharedlib"
                | "application/x-mach-binary"
                | "application/vnd.microsoft.portable-executable"
                | "application/x-msdownload"
                | "application/x-sh"
                | "application/wasm"
        )
    {
        return Err(AppError::InvalidInput {
            message: "Rejected executable or active markup MIME type".to_owned(),
        });
    }

    match media_kind {
        MediaKindDto::Image => {
            let allowed = match (usage_scope, inferred) {
                (MediaUsageScope::Avatar, Some("image/jpeg" | "image/png" | "image/webp"))
                | (
                    MediaUsageScope::Message,
                    Some("image/jpeg" | "image/png" | "image/webp" | "image/gif"),
                ) => inferred,
                _ => None,
            };
            allowed
                .map(str::to_owned)
                .ok_or_else(|| AppError::InvalidInput {
                    message: "Image Magic Bytes do not match an allowed raster image format"
                        .to_owned(),
                })
        }
        MediaKindDto::Video => match inferred {
            Some(mime @ ("video/mp4" | "video/webm" | "video/quicktime" | "video/x-matroska")) => {
                Ok(mime.to_owned())
            }
            _ => Err(AppError::InvalidInput {
                message: "Video Magic Bytes do not match an allowed video format".to_owned(),
            }),
        },
        MediaKindDto::Audio => match inferred {
            Some(
                mime @ ("audio/mpeg" | "audio/ogg" | "audio/opus" | "audio/x-wav" | "audio/wav"
                | "audio/mp4" | "audio/m4a" | "audio/aac" | "audio/x-flac" | "audio/flac"
                | "video/webm"),
            ) => Ok(mime.to_owned()),
            _ => Err(AppError::InvalidInput {
                message: "Audio Magic Bytes do not match an allowed audio format".to_owned(),
            }),
        },
        MediaKindDto::File => {
            if let Some(mime) = inferred {
                return Ok(mime.to_owned());
            }
            if std::str::from_utf8(header_bytes).is_ok() {
                return Ok("text/plain".to_owned());
            }
            Ok("application/octet-stream".to_owned())
        }
    }
}

/// Strictly validates thumbnail Magic Bytes: ONLY `image/jpeg`, `image/png`, or `image/webp` (`HRK-G2-01`).
pub fn validate_thumbnail_magic_bytes(header_bytes: &[u8]) -> Result<String, AppError> {
    if contains_dangerous_magic_or_markup(header_bytes) {
        return Err(AppError::InvalidInput {
            message: "Thumbnail rejected: unsafe or spoofed content".to_owned(),
        });
    }
    match infer::get(header_bytes).map(|k| k.mime_type()) {
        Some(mime @ ("image/jpeg" | "image/png" | "image/webp")) => Ok(mime.to_owned()),
        _ => Err(AppError::InvalidInput {
            message: "Thumbnail Magic Bytes must be image/jpeg, image/png, or image/webp"
                .to_owned(),
        }),
    }
}

fn headers_to_map(pairs: Vec<(String, String)>) -> BTreeMap<String, String> {
    pairs.into_iter().collect()
}

fn build_local_stream_url(base: &str, media_id: Uuid, is_upload: bool, is_thumb: bool) -> String {
    let suffix = if is_upload { "upload-stream" } else { "stream" };
    let query = if is_thumb { "?part=thumbnail" } else { "" };
    format!("{base}/api/v1/media/{media_id}/{suffix}{query}")
}

/// `POST /api/v1/media/presign-upload`
pub async fn presign_upload(
    State(state): State<MediaState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Json(body): Json<PresignUploadRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let (clean_name, sha256_hex, total_reserved_bytes) = validate_presign_input(&body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    // RBAC check for MESSAGE or Group AVATAR.
    if let Some(conv_id) = body.conversation_id {
        let role = state
            .repo
            .member_role(conv_id, principal.user_id)
            .await
            .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
        let allowed = match body.usage_scope {
            MediaUsageScope::Message => role.is_some(),
            MediaUsageScope::Avatar => matches!(role.as_deref(), Some("OWNER" | "ADMIN")),
        };
        if !allowed {
            return Err(HttpError::with_request_id(AppError::Forbidden, req_id.0));
        }
    }

    let now = state.clock.now_utc();
    let quota_date = now.date_naive();

    // Atomic Quota Reservation (`HRK-G2-01`)
    let reserved = state
        .repo
        .reserve_daily_quota(principal.user_id, quota_date, total_reserved_bytes, now)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    if reserved.is_none() {
        return Err(HttpError::with_request_id(
            AppError::QuotaExceeded,
            req_id.0,
        ));
    }

    let presign_result = execute_presign_after_quota(
        &state,
        principal.user_id,
        &body,
        clean_name,
        sha256_hex,
        now,
    )
    .await;

    match presign_result {
        Ok(resp) => Ok((StatusCode::CREATED, Json(resp))),
        Err(err) => {
            // `gate-2-critique.md` §5 #2: refund quota ONLY on internal 5xx server/storage failures.
            if err.http_status().is_server_error()
                && let Err(refund_err) = state
                    .repo
                    .refund_daily_quota(
                        principal.user_id,
                        quota_date,
                        total_reserved_bytes,
                        state.clock.now_utc(),
                    )
                    .await
            {
                warn!(
                    service = "gateway",
                    request_id = %req_id.0,
                    error_code = refund_err.error_code().as_str(),
                    "failed to refund daily media quota after 5xx presign failure"
                );
            }
            Err(HttpError::with_request_id(err, req_id.0))
        }
    }
}

async fn execute_presign_after_quota(
    state: &MediaState,
    uploader_id: Uuid,
    body: &PresignUploadRequest,
    file_name: String,
    sha256_hex: String,
    now: DateTime<Utc>,
) -> Result<PresignUploadResponse, AppError> {
    let media_id = Uuid::now_v7();
    let owner_id = match body.usage_scope {
        MediaUsageScope::Message => uploader_id,
        MediaUsageScope::Avatar => body.conversation_id.unwrap_or(uploader_id),
    };
    let (object_key, thumbnail_object_key) = build_media_object_keys(
        body.usage_scope,
        owner_id,
        media_id,
        now.date_naive(),
        body.has_thumbnail,
    );
    let ttl_days = i64::from(state.config_store.load().server_ttl_days);
    let expires_at = match body.usage_scope {
        MediaUsageScope::Message => Some(now + Duration::days(ttl_days)),
        MediaUsageScope::Avatar => None,
    };

    let backend_kind = state.storage.backend_kind();
    let new_obj = NewMediaObject {
        id: media_id,
        usage_scope: body.usage_scope,
        conversation_id: body.conversation_id,
        uploader_id,
        storage_backend: backend_kind,
        object_key: object_key.clone(),
        thumbnail_object_key: thumbnail_object_key.clone(),
        file_name,
        declared_size_bytes: body.declared_size_bytes,
        sha256_hex: sha256_hex.clone(),
        media_kind: body.media_kind,
        width: body.width,
        height: body.height,
        expires_at,
        created_at: now,
    };

    state.repo.insert_media_object(&new_obj).await?;

    let main_req = PresignedUploadRequest {
        object_key,
        content_length: body.declared_size_bytes,
        sha256_hex,
        expires_in_secs: DEFAULT_PRESIGN_TTL_SECS,
    };
    let main_presigned = state
        .storage_breaker
        .call(|| state.storage.presign_put(&main_req))
        .await?;

    let (thumbnail_upload_url, thumbnail_required_headers) =
        if let Some(ref thumb_key) = thumbnail_object_key {
            let thumb_size = body.thumbnail_size_bytes.unwrap_or(0);
            let thumb_sha = match body.thumbnail_sha256_hex.as_deref() {
                Some(raw) => validate_sha256_hex(raw)?,
                None => "UNSIGNED-PAYLOAD".to_owned(),
            };
            let thumb_req = PresignedUploadRequest {
                object_key: thumb_key.clone(),
                content_length: thumb_size,
                sha256_hex: thumb_sha,
                expires_in_secs: DEFAULT_PRESIGN_TTL_SECS,
            };
            let thumb_presigned = state
                .storage_breaker
                .call(|| state.storage.presign_put(&thumb_req))
                .await?;
            let url = if backend_kind == StorageBackendKind::LocalFs {
                build_local_stream_url(&state.public_base_url, media_id, true, true)
            } else {
                thumb_presigned.url
            };
            (
                Some(url),
                Some(headers_to_map(thumb_presigned.required_headers)),
            )
        } else {
            (None, None)
        };

    let upload_url = if backend_kind == StorageBackendKind::LocalFs {
        build_local_stream_url(&state.public_base_url, media_id, true, false)
    } else {
        main_presigned.url
    };

    let presign_expires_at =
        now + Duration::seconds(i64::try_from(main_presigned.expires_in_secs).unwrap_or(300));

    Ok(PresignUploadResponse {
        media_id,
        storage_backend: backend_kind.as_db_str().to_owned(),
        upload_method: "PUT".to_owned(),
        upload_url,
        required_headers: headers_to_map(main_presigned.required_headers),
        thumbnail_upload_url,
        thumbnail_required_headers,
        expires_at: presign_expires_at,
    })
}

async fn reject_and_delete_media_pair(
    state: &MediaState,
    record: &MediaObjectRecord,
    now: DateTime<Utc>,
    reason: &str,
) -> AppError {
    let keys = record.all_object_keys();
    if let Err(del_err) = state
        .storage_breaker
        .call(|| state.storage.delete_objects(&keys))
        .await
    {
        warn!(
            service = "gateway",
            media_id = %record.id,
            error_code = del_err.error_code().as_str(),
            "failed to delete invalid media pair from object storage"
        );
    }
    if let Err(db_err) = state.repo.mark_revoked(record.id, now).await {
        warn!(
            service = "gateway",
            media_id = %record.id,
            error_code = db_err.error_code().as_str(),
            "failed to mark invalid media object REVOKED"
        );
    }
    // Intentionally keep daily quota reserved (`gate-2-critique.md` §5 #2).
    AppError::InvalidInput {
        message: reason.to_owned(),
    }
}

/// `POST /api/v1/media/{media_id}/complete`
pub async fn complete_upload(
    State(state): State<MediaState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(media_id): Path<Uuid>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let record = state
        .repo
        .get_media_object(media_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0.clone()))?;

    if record.uploader_id != principal.user_id {
        return Err(HttpError::with_request_id(AppError::Forbidden, req_id.0));
    }

    // Idempotent fast-path: READY -> 200 OK
    if record.status == "READY" {
        return Ok((
            StatusCode::OK,
            Json(CompleteUploadResponse {
                media_id: record.id,
                status: "READY".to_owned(),
                detected_mime: record
                    .detected_mime
                    .unwrap_or_else(|| "application/octet-stream".to_owned()),
                actual_size_bytes: record
                    .actual_size_bytes
                    .and_then(|v| u64::try_from(v).ok())
                    .unwrap_or(0),
                expires_at: record.expires_at,
            }),
        ));
    }
    if matches!(record.status.as_str(), "EXPIRED" | "REVOKED") {
        return Err(HttpError::with_request_id(AppError::MediaExpired, req_id.0));
    }

    let now = state.clock.now_utc();
    let (detected_mime, actual_size_bytes) = verify_uploaded_objects(&state, &record, now)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    state
        .repo
        .mark_ready(record.id, &detected_mime, actual_size_bytes, now)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    info!(
        service = "gateway",
        request_id = %req_id.0,
        media_id = %record.id,
        detected_mime = %detected_mime,
        actual_size_bytes,
        "completed media upload verification"
    );

    Ok((
        StatusCode::OK,
        Json(CompleteUploadResponse {
            media_id: record.id,
            status: "READY".to_owned(),
            detected_mime,
            actual_size_bytes,
            expires_at: record.expires_at,
        }),
    ))
}

async fn verify_uploaded_objects(
    state: &MediaState,
    record: &MediaObjectRecord,
    now: DateTime<Utc>,
) -> Result<(String, u64), AppError> {
    let scope = MediaUsageScope::from_db_str(&record.usage_scope)?;
    let kind = MediaKindDto::from_db_str(&record.media_kind)?;
    let declared_u64 = u64::try_from(record.declared_size_bytes).unwrap_or(0);
    let max_allowed = match scope {
        MediaUsageScope::Message => MAX_ATTACHMENT_BYTES,
        MediaUsageScope::Avatar => MAX_AVATAR_BYTES,
    };

    // 1. HEAD + Range(0..=8191) on primary object_key
    let main_head = state
        .storage_breaker
        .call(|| state.storage.head_object(&record.object_key))
        .await?;
    let Some(head_info) = main_head else {
        return Err(reject_and_delete_media_pair(
            state,
            record,
            now,
            "Uploaded media object not found in storage",
        )
        .await);
    };
    if head_info.content_length == 0
        || head_info.content_length > max_allowed
        || head_info.content_length != declared_u64
    {
        return Err(reject_and_delete_media_pair(
            state,
            record,
            now,
            "Uploaded media size does not match declared_size_bytes or exceeds limit",
        )
        .await);
    }

    let main_header = state
        .storage_breaker
        .call(|| {
            state
                .storage
                .read_range(&record.object_key, 0, MAGIC_BYTES_RANGE_END)
        })
        .await?;
    let Ok(detected_mime) = validate_main_magic_bytes(kind, scope, &main_header) else {
        return Err(reject_and_delete_media_pair(
            state,
            record,
            now,
            "Uploaded media Magic Bytes failed security validation",
        )
        .await);
    };

    // 2. HEAD + Range(0..=8191) on thumbnail_object_key (`HRK-G2-01`)
    if let Some(ref thumb_key) = record.thumbnail_object_key {
        let thumb_head = state
            .storage_breaker
            .call(|| state.storage.head_object(thumb_key))
            .await?;
        let Some(t_info) = thumb_head else {
            return Err(reject_and_delete_media_pair(
                state,
                record,
                now,
                "Uploaded thumbnail object not found in storage",
            )
            .await);
        };
        if t_info.content_length == 0 || t_info.content_length > MAX_THUMBNAIL_BYTES {
            return Err(reject_and_delete_media_pair(
                state,
                record,
                now,
                "Uploaded thumbnail exceeds 512 KiB or is empty",
            )
            .await);
        }
        let thumb_header = state
            .storage_breaker
            .call(|| {
                state
                    .storage
                    .read_range(thumb_key, 0, MAGIC_BYTES_RANGE_END)
            })
            .await?;
        if validate_thumbnail_magic_bytes(&thumb_header).is_err() {
            return Err(reject_and_delete_media_pair(
                state,
                record,
                now,
                "Uploaded thumbnail Magic Bytes must be image/jpeg, image/png, or image/webp",
            )
            .await);
        }
    }

    Ok((detected_mime, head_info.content_length))
}

async fn authorize_media_download(
    state: &MediaState,
    user_id: Uuid,
    media_id: Uuid,
    now: DateTime<Utc>,
) -> Result<MediaObjectRecord, AppError> {
    let record = state
        .repo
        .get_media_object(media_id)
        .await?
        .ok_or(AppError::NotFound)?;

    let scope = MediaUsageScope::from_db_str(&record.usage_scope)?;
    if scope == MediaUsageScope::Message {
        let conv_id = record.conversation_id.ok_or(AppError::Forbidden)?;
        if state.repo.member_role(conv_id, user_id).await?.is_none() {
            return Err(AppError::Forbidden);
        }
    }

    if matches!(record.status.as_str(), "EXPIRED" | "REVOKED")
        || record.expires_at.is_some_and(|exp| exp <= now)
    {
        return Err(AppError::MediaExpired);
    }
    if record.status != "READY" {
        return Err(AppError::Conflict {
            message: "Media upload is not completed yet".to_owned(),
        });
    }
    Ok(record)
}

/// `GET /api/v1/media/{media_id}/download-url`
pub async fn get_download_url(
    State(state): State<MediaState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(media_id): Path<Uuid>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let now = state.clock.now_utc();
    let record = authorize_media_download(&state, principal.user_id, media_id, now)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let detected_mime = record
        .detected_mime
        .clone()
        .unwrap_or_else(|| "application/octet-stream".to_owned());
    let backend_kind = state.storage.backend_kind();

    let main_dl_req = PresignedDownloadRequest {
        object_key: record.object_key.clone(),
        file_name: record.file_name.clone(),
        content_type: detected_mime.clone(),
        allow_inline: true,
        expires_in_secs: DEFAULT_PRESIGN_TTL_SECS,
    };
    let signed_main = state
        .storage_breaker
        .call(|| state.storage.presign_get(&main_dl_req))
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let download_url = if backend_kind == StorageBackendKind::LocalFs {
        build_local_stream_url(&state.public_base_url, record.id, false, false)
    } else {
        signed_main
    };

    let thumbnail_download_url = if let Some(ref thumb_key) = record.thumbnail_object_key {
        let thumb_dl_req = PresignedDownloadRequest {
            object_key: thumb_key.clone(),
            file_name: format!("thumb_{}", record.file_name),
            content_type: "image/jpeg".to_owned(),
            allow_inline: true,
            expires_in_secs: DEFAULT_PRESIGN_TTL_SECS,
        };
        let signed_thumb = state
            .storage_breaker
            .call(|| state.storage.presign_get(&thumb_dl_req))
            .await
            .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
        let url = if backend_kind == StorageBackendKind::LocalFs {
            build_local_stream_url(&state.public_base_url, record.id, false, true)
        } else {
            signed_thumb
        };
        Some(url)
    } else {
        None
    };

    let actual_size_bytes = record
        .actual_size_bytes
        .unwrap_or(record.declared_size_bytes);
    Ok((
        StatusCode::OK,
        Json(DownloadUrlResponse {
            download_url,
            thumbnail_download_url,
            detected_mime,
            file_name: record.file_name,
            actual_size_bytes: u64::try_from(actual_size_bytes).unwrap_or(0),
            expires_at: record.expires_at,
        }),
    ))
}

/// `PUT /api/v1/media/{media_id}/upload-stream` (`LocalFsStorage` fallback, `<= 64 KiB` chunks).
pub async fn upload_stream(
    State(state): State<MediaState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(media_id): Path<Uuid>,
    Query(query): Query<StreamPartQuery>,
    headers: HeaderMap,
    body: Body,
) -> Result<impl IntoResponse, HttpError> {
    let Some(ref local_fs) = state.local_fs else {
        return Err(HttpError::with_request_id(AppError::NotFound, req_id.0));
    };

    let disk_pct = state
        .disk_probe
        .media_disk_usage_pct()
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    if disk_pct > MAX_LOCAL_DISK_USAGE_PCT {
        return Err(HttpError::with_request_id(
            AppError::ExternalUnavailable {
                service: "local_disk",
            },
            req_id.0,
        ));
    }

    let record = state
        .repo
        .get_media_object(media_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0.clone()))?;

    if record.uploader_id != principal.user_id {
        return Err(HttpError::with_request_id(AppError::Forbidden, req_id.0));
    }
    if record.status != "UPLOADING" {
        return Err(HttpError::with_request_id(
            AppError::Conflict {
                message: "Media object is no longer accepting uploads".to_owned(),
            },
            req_id.0,
        ));
    }

    let is_thumb = query.part.as_deref() == Some("thumbnail");
    let (target_key, max_bytes) = if is_thumb {
        let Some(ref thumb_key) = record.thumbnail_object_key else {
            return Err(HttpError::with_request_id(
                AppError::InvalidInput {
                    message: "Media object does not expect a thumbnail".to_owned(),
                },
                req_id.0,
            ));
        };
        (thumb_key.as_str(), MAX_THUMBNAIL_BYTES)
    } else {
        let declared = u64::try_from(record.declared_size_bytes).unwrap_or(MAX_ATTACHMENT_BYTES);
        (
            record.object_key.as_str(),
            declared.min(MAX_ATTACHMENT_BYTES),
        )
    };

    if let Some(cl_val) = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        && cl_val > max_bytes
    {
        return Err(HttpError::with_request_id(
            AppError::PayloadTooLarge {
                message: "Content-Length exceeds allowed upload size".to_owned(),
            },
            req_id.0,
        ));
    }

    stream_body_to_local_file(local_fs, target_key, max_bytes, body)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok(StatusCode::OK)
}

async fn stream_body_to_local_file(
    local_fs: &LocalFsStorage,
    object_key: &str,
    max_bytes: u64,
    body: Body,
) -> Result<(), AppError> {
    let target_path = local_fs.resolve_path(object_key)?;
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
    }
    let tmp_path = target_path.with_extension(format!("part.{}", Uuid::now_v7()));
    let mut file = fs::File::create(&tmp_path)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let mut written: u64 = 0;
    let mut data_stream = body.into_data_stream();
    while let Some(chunk_res) = data_stream.next().await {
        let chunk = match chunk_res {
            Ok(bytes) => bytes,
            Err(err) => {
                let _ = fs::remove_file(&tmp_path).await;
                return Err(AppError::InvalidInput {
                    message: format!("upload stream interrupted: {err}"),
                });
            }
        };
        let chunk_len = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if written.saturating_add(chunk_len) > max_bytes {
            let _ = fs::remove_file(&tmp_path).await;
            return Err(AppError::PayloadTooLarge {
                message: "Upload stream exceeded maximum size limit".to_owned(),
            });
        }
        // Write in slices <= 64 KiB to strictly cap peak per-stream RAM.
        for slice in chunk.chunks(LOCAL_STREAM_CHUNK_BYTES) {
            if let Err(err) = file.write_all(slice).await {
                let _ = fs::remove_file(&tmp_path).await;
                return Err(AppError::Storage(Box::new(err)));
            }
        }
        written = written.saturating_add(chunk_len);
    }

    if let Err(err) = file.flush().await {
        let _ = fs::remove_file(&tmp_path).await;
        return Err(AppError::Storage(Box::new(err)));
    }
    drop(file);

    fs::rename(&tmp_path, &target_path)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(())
}

/// Parses a single HTTP `Range: bytes=...` header into an inclusive `(start, end)` byte range.
#[must_use]
pub fn parse_single_byte_range(header_val: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = header_val.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start_str, end_str) = spec.split_once('-')?;
    let last_byte = total_len.saturating_sub(1);

    if start_str.is_empty() {
        let suffix: u64 = end_str.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix);
        return Some((start, last_byte));
    }

    let start: u64 = start_str.trim().parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_str.trim().is_empty() {
        last_byte
    } else {
        let parsed_end: u64 = end_str.trim().parse().ok()?;
        parsed_end.min(last_byte)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

/// `GET /api/v1/media/{media_id}/stream` (`LocalFsStorage` fallback with `nosniff` + `Range` + `<= 64 KiB`).
pub async fn download_stream(
    State(state): State<MediaState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(media_id): Path<Uuid>,
    Query(query): Query<StreamPartQuery>,
    headers: HeaderMap,
) -> Result<Response, HttpError> {
    let Some(ref local_fs) = state.local_fs else {
        return Err(HttpError::with_request_id(AppError::NotFound, req_id.0));
    };

    let now = state.clock.now_utc();
    let record = authorize_media_download(&state, principal.user_id, media_id, now)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let is_thumb = query.part.as_deref() == Some("thumbnail");
    let (object_key, mime, file_name) = if is_thumb {
        let Some(ref thumb_key) = record.thumbnail_object_key else {
            return Err(HttpError::with_request_id(AppError::NotFound, req_id.0));
        };
        (
            thumb_key.as_str(),
            "image/jpeg".to_owned(),
            format!("thumb_{}", record.file_name),
        )
    } else {
        (
            record.object_key.as_str(),
            record
                .detected_mime
                .clone()
                .unwrap_or_else(|| "application/octet-stream".to_owned()),
            record.file_name.clone(),
        )
    };

    let path = local_fs
        .resolve_path(object_key)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let file = match fs::File::open(&path).await {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(HttpError::with_request_id(AppError::MediaExpired, req_id.0));
        }
        Err(err) => {
            return Err(HttpError::with_request_id(
                AppError::Storage(Box::new(err)),
                req_id.0,
            ));
        }
    };

    build_local_file_stream_response(file, &headers, &mime, &file_name)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))
}

async fn build_local_file_stream_response(
    mut file: fs::File,
    headers: &HeaderMap,
    mime: &str,
    file_name: &str,
) -> Result<Response, AppError> {
    let total_len = file
        .metadata()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?
        .len();

    let range_header = headers.get(RANGE).and_then(|v| v.to_str().ok());
    let (status, start, remaining, content_range) = if let Some(raw_range) = range_header {
        if let Some((start, end)) = parse_single_byte_range(raw_range, total_len) {
            let len = end.saturating_sub(start).saturating_add(1);
            (
                StatusCode::PARTIAL_CONTENT,
                start,
                len,
                Some(format!("bytes {start}-{end}/{total_len}")),
            )
        } else {
            let mut resp = Response::new(Body::empty());
            *resp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            if let Ok(val) = HeaderValue::from_str(&format!("bytes */{total_len}")) {
                resp.headers_mut().insert(CONTENT_RANGE, val);
            }
            resp.headers_mut().insert(
                X_CONTENT_TYPE_OPTIONS.clone(),
                HeaderValue::from_static("nosniff"),
            );
            return Ok(resp);
        }
    } else {
        (StatusCode::OK, 0, total_len, None)
    };

    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
    }

    let body_stream = stream::unfold((file, remaining), |(mut f, rem)| async move {
        if rem == 0 {
            return None;
        }
        let to_read = usize::try_from(rem.min(LOCAL_STREAM_CHUNK_BYTES as u64))
            .unwrap_or(LOCAL_STREAM_CHUNK_BYTES);
        let mut buf = vec![0_u8; to_read];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                let next_rem = rem.saturating_sub(u64::try_from(n).unwrap_or(0));
                Some((Ok::<Bytes, std::io::Error>(Bytes::from(buf)), (f, next_rem)))
            }
            Err(err) => Some((Err(err), (f, 0))),
        }
    });

    let disposition = build_content_disposition(file_name, mime, true);
    let mut resp = Response::new(Body::from_stream(body_stream));
    *resp.status_mut() = status;
    let hdrs = resp.headers_mut();
    hdrs.insert(
        X_CONTENT_TYPE_OPTIONS.clone(),
        HeaderValue::from_static("nosniff"),
    );
    hdrs.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(ct) = HeaderValue::from_str(mime) {
        hdrs.insert(CONTENT_TYPE, ct);
    }
    if let Ok(cd) = HeaderValue::from_str(&disposition) {
        hdrs.insert(CONTENT_DISPOSITION, cd);
    }
    if let Ok(cl) = HeaderValue::from_str(&remaining.to_string()) {
        hdrs.insert(CONTENT_LENGTH, cl);
    }
    if let Some(cr) = content_range
        && let Ok(cr_val) = HeaderValue::from_str(&cr)
    {
        hdrs.insert(CONTENT_RANGE, cr_val);
    }
    Ok(resp)
}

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
        .route("/api/v1/media/{media_id}/upload-stream", put(upload_stream))
        .route("/api/v1/media/{media_id}/stream", get(download_stream))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Router;
    use axum::body::Body;
    use axum::extract::FromRef;
    use axum::http::{Method, Request, StatusCode, header};
    use chrono::{TimeZone, Utc};
    use serde_json::{Value, json};
    use tempfile::tempdir;
    use tower::ServiceExt as _;
    use uuid::Uuid;

    use chat_common::clock::{Clock as _, FixedClock};
    use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
    use chat_common::error::ErrorCode;
    use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
    use chat_common::storage::{
        LocalFsStorage, ObjectStorage as _, S3PresignedStorage, S3StorageConfig,
    };
    use chat_sync_engine::ttl_gc::NoopDiskUsageProbe;

    use super::{
        InMemoryMediaRepository, MediaRepository as _, MediaState, MediaUsageScope,
        build_media_object_keys, router,
    };
    use crate::circuit_breaker::{CircuitBreaker, CircuitBreakerConfig, ExternalService};
    use crate::middleware::auth_jwt::AuthJwtState;
    use crate::middleware::rate_limit::RateLimitState;
    use crate::ws::session::MokaSessionRevocationCache;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// Minimal valid 1x1 PNG header bytes recognized by `infer` as `image/png`.
    const VALID_PNG_BYTES: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89,
    ];
    /// Minimal valid JPEG SOI + APP0 JFIF header recognized by `infer` as `image/jpeg`.
    const VALID_JPEG_BYTES: &[u8] = &[
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xD9,
    ];

    #[derive(Clone)]
    struct TestState {
        media: MediaState,
        jwt: AuthJwtState,
    }

    impl FromRef<TestState> for MediaState {
        fn from_ref(input: &TestState) -> Self {
            input.media.clone()
        }
    }

    impl FromRef<TestState> for AuthJwtState {
        fn from_ref(input: &TestState) -> Self {
            input.jwt.clone()
        }
    }

    struct LocalHarness {
        _dir: tempfile::TempDir,
        app: Router,
        jwt: AuthJwtState,
        clock: Arc<FixedClock>,
        repo: Arc<InMemoryMediaRepository>,
        local_fs: Arc<LocalFsStorage>,
    }

    fn build_local_harness() -> Result<LocalHarness, Box<dyn std::error::Error>> {
        let dir = tempdir()?;
        let start = Utc
            .with_ymd_and_hms(2026, 11, 22, 12, 0, 0)
            .single()
            .ok_or_else(|| "invalid UTC date".to_owned())?;
        let clock = Arc::new(FixedClock::new(start));
        let codec = Arc::new(Ed25519JwtCodec::from_seed(
            [51_u8; 32],
            "chat-server",
            "chat-client",
        ));
        let jwt = AuthJwtState::new(
            codec,
            Arc::new(MokaSessionRevocationCache::default()),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        );
        let repo = Arc::new(InMemoryMediaRepository::new());
        let local_fs = Arc::new(LocalFsStorage::new(dir.path(), "https://chat.local"));
        let breaker = Arc::new(CircuitBreaker::with_clock(
            CircuitBreakerConfig::default_for(ExternalService::ObjectStorage),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        )?);
        let config_store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default())?);

        let media = MediaState {
            repo: Arc::clone(&repo) as Arc<_>,
            storage: Arc::clone(&local_fs) as Arc<_>,
            local_fs: Some(Arc::clone(&local_fs)),
            storage_breaker: breaker,
            config_store,
            rate_limiter: Arc::new(RateLimitState::new()),
            disk_probe: Arc::new(NoopDiskUsageProbe),
            clock: Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
            public_base_url: "https://chat.local".to_owned(),
        };
        let app = router().with_state(TestState {
            media,
            jwt: jwt.clone(),
        });
        Ok(LocalHarness {
            _dir: dir,
            app,
            jwt,
            clock,
            repo,
            local_fs,
        })
    }

    fn issue_token(
        jwt: &AuthJwtState,
        clock: &FixedClock,
        user_id: Uuid,
    ) -> Result<String, String> {
        jwt.jwt_codec
            .issue_access_token(
                user_id,
                Uuid::now_v7(),
                1,
                clock.now_unix_secs(),
                ACCESS_TOKEN_TTL_SECS,
            )
            .map(|tok| tok.expose().clone())
            .map_err(|err| format!("issue token failed: {err}"))
    }

    async fn read_json(
        resp: axum::response::Response,
    ) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 128 * 1024).await?;
        let val = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)?
        };
        Ok((status, val))
    }

    #[test]
    fn media_object_key_prefixes_separate_ttl_messages_from_persistent_avatars() -> TestResult {
        // Arrange
        let owner = Uuid::now_v7();
        let media = Uuid::now_v7();
        let date = chrono::NaiveDate::from_ymd_opt(2026, 11, 22)
            .ok_or_else(|| "invalid date".to_owned())?;

        // Act
        let (msg_key, msg_thumb) =
            build_media_object_keys(MediaUsageScope::Message, owner, media, date, true);
        let (av_key, av_thumb) =
            build_media_object_keys(MediaUsageScope::Avatar, owner, media, date, false);

        // Assert
        assert_eq!(msg_key, format!("msg/2026-11-22/{media}"));
        assert_eq!(msg_thumb, Some(format!("msg/2026-11-22/{media}_thumb")));
        assert_eq!(av_key, format!("avatar/{owner}/{media}"));
        assert!(av_thumb.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn atomic_quota_reservation_handles_50_concurrent_presign_requests_without_exceeding_100_mib()
    -> TestResult {
        // Arrange: 50 parallel 5 MiB presign requests -> strictly 20 succeed (100 MiB), 30 get 429 QUOTA_EXCEEDED
        let harness = build_local_harness()?;
        let user_id = Uuid::now_v7();
        let conv_id = Uuid::now_v7();
        harness.repo.add_member(conv_id, user_id, "MEMBER").await;
        let token = issue_token(&harness.jwt, &harness.clock, user_id)?;

        let five_mib: u64 = 5 * 1024 * 1024;
        let payload = json!({
            "usage_scope": "MESSAGE",
            "conversation_id": conv_id,
            "file_name": "photo.png",
            "declared_size_bytes": five_mib,
            "media_kind": "IMAGE",
            "sha256_hex": "a".repeat(64),
            "width": 1024,
            "height": 768,
            "has_thumbnail": false
        })
        .to_string();

        // Act: spawn 50 concurrent presign requests
        let mut handles = Vec::with_capacity(50);
        for _ in 0..50 {
            let app = harness.app.clone();
            let tok = token.clone();
            let body = payload.clone();
            handles.push(tokio::spawn(async move {
                let req = Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/media/presign-upload")
                    .header(header::AUTHORIZATION, format!("Bearer {tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body));
                match req {
                    Ok(r) => app.oneshot(r).await.map(|resp| resp.status()).ok(),
                    Err(_) => None,
                }
            }));
        }

        let mut created_count: usize = 0;
        let mut quota_exceeded_count: usize = 0;
        for h in handles {
            if let Ok(Some(st)) = h.await {
                if st == StatusCode::CREATED {
                    created_count += 1;
                } else if st == StatusCode::TOO_MANY_REQUESTS {
                    quota_exceeded_count += 1;
                }
            }
        }

        let total_used = harness
            .repo
            .quota_used(user_id, harness.clock.now_utc().date_naive())
            .await;

        // Assert
        assert_eq!(created_count, 20);
        assert_eq!(quota_exceeded_count, 30);
        assert_eq!(total_used, 104_857_600);
        Ok(())
    }

    #[tokio::test]
    async fn spoofed_main_or_thumbnail_deletes_both_objects_and_keeps_quota_while_5xx_refunds_quota()
    -> TestResult {
        // Arrange
        let harness = build_local_harness()?;
        let user_id = Uuid::now_v7();
        let conv_id = Uuid::now_v7();
        harness.repo.add_member(conv_id, user_id, "MEMBER").await;
        let token = issue_token(&harness.jwt, &harness.clock, user_id)?;
        let today = harness.clock.now_utc().date_naive();

        // Act 1: Presign with valid main PNG + spoofed HTML thumbnail
        let main_len = u64::try_from(VALID_PNG_BYTES.len())?;
        let bad_thumb = b"<!DOCTYPE html><script>alert(1)</script>";
        let thumb_len = u64::try_from(bad_thumb.len())?;

        let presign_req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/media/presign-upload")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "usage_scope": "MESSAGE",
                    "conversation_id": conv_id,
                    "file_name": "pic.png",
                    "declared_size_bytes": main_len,
                    "media_kind": "IMAGE",
                    "sha256_hex": "b".repeat(64),
                    "width": 1,
                    "height": 1,
                    "has_thumbnail": true,
                    "thumbnail_size_bytes": thumb_len
                })
                .to_string(),
            ))?;
        let (pre_st, pre_json) = read_json(harness.app.clone().oneshot(presign_req).await?).await?;
        assert_eq!(pre_st, StatusCode::CREATED);
        let media_id_str = pre_json["media_id"]
            .as_str()
            .ok_or_else(|| "missing media_id".to_owned())?;
        let media_id = Uuid::parse_str(media_id_str)?;

        let rec = harness
            .repo
            .get_media_object(media_id)
            .await?
            .ok_or_else(|| "missing media record".to_owned())?;
        let thumb_key = rec
            .thumbnail_object_key
            .clone()
            .ok_or_else(|| "missing thumb key".to_owned())?;

        // Upload valid main PNG and spoofed HTML thumbnail
        harness
            .local_fs
            .write_bytes(&rec.object_key, VALID_PNG_BYTES)
            .await?;
        harness.local_fs.write_bytes(&thumb_key, bad_thumb).await?;

        // Act 2: POST /complete -> 400 INVALID_INPUT, BOTH objects deleted, quota KEPT reserved!
        let complete_req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/media/{media_id}/complete"))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())?;
        let (comp_st, comp_json) =
            read_json(harness.app.clone().oneshot(complete_req).await?).await?;
        let quota_after_spoof = harness.repo.quota_used(user_id, today).await;
        let main_exists_after = harness.local_fs.head_object(&rec.object_key).await?;
        let thumb_exists_after = harness.local_fs.head_object(&thumb_key).await?;

        // Act 3: Inject internal DB 5xx on next presign -> quota MUST be refunded!
        harness.repo.fail_next_insert().await;
        let fail_5xx_req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/media/presign-upload")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "usage_scope": "MESSAGE",
                    "conversation_id": conv_id,
                    "file_name": "retry.png",
                    "declared_size_bytes": 1_000_000,
                    "media_kind": "IMAGE",
                    "sha256_hex": "c".repeat(64),
                    "has_thumbnail": false
                })
                .to_string(),
            ))?;
        let (st_5xx, _) = read_json(harness.app.oneshot(fail_5xx_req).await?).await?;
        let quota_after_5xx = harness.repo.quota_used(user_id, today).await;

        // Assert
        assert_eq!(comp_st, StatusCode::BAD_REQUEST);
        assert_eq!(comp_json["error_code"], ErrorCode::InvalidInput.as_str());
        assert!(main_exists_after.is_none());
        assert!(thumb_exists_after.is_none());
        assert_eq!(quota_after_spoof, main_len + thumb_len);
        assert_eq!(st_5xx, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(quota_after_5xx, main_len + thumb_len);
        Ok(())
    }

    async fn presign_image_with_thumb(
        app: &Router,
        jwt: &str,
        conv_id: Uuid,
        main_len: u64,
        thumb_len: u64,
    ) -> Result<Uuid, Box<dyn std::error::Error>> {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/media/presign-upload")
            .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "usage_scope": "MESSAGE",
                    "conversation_id": conv_id,
                    "file_name": "valid.png",
                    "declared_size_bytes": main_len,
                    "media_kind": "IMAGE",
                    "sha256_hex": "d".repeat(64),
                    "width": 1,
                    "height": 1,
                    "has_thumbnail": true,
                    "thumbnail_size_bytes": thumb_len
                })
                .to_string(),
            ))?;
        let (st, json) = read_json(app.clone().oneshot(req).await?).await?;
        assert_eq!(st, StatusCode::CREATED);
        let id_str = json["media_id"]
            .as_str()
            .ok_or_else(|| "missing media_id".to_owned())?;
        Ok(Uuid::parse_str(id_str)?)
    }

    #[tokio::test]
    async fn spoofed_svg_main_image_deletes_both_main_and_valid_thumbnail() -> TestResult {
        // Arrange
        let harness = build_local_harness()?;
        let user_id = Uuid::now_v7();
        let conv_id = Uuid::now_v7();
        harness.repo.add_member(conv_id, user_id, "MEMBER").await;
        let token = issue_token(&harness.jwt, &harness.clock, user_id)?;
        let svg_payload = b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"></svg>";
        let main_len = u64::try_from(svg_payload.len())?;
        let thumb_len = u64::try_from(VALID_JPEG_BYTES.len())?;

        let media_id =
            presign_image_with_thumb(&harness.app, &token, conv_id, main_len, thumb_len).await?;
        let rec = harness
            .repo
            .get_media_object(media_id)
            .await?
            .ok_or_else(|| "missing record".to_owned())?;
        let thumb_key = rec
            .thumbnail_object_key
            .clone()
            .ok_or_else(|| "missing thumb key".to_owned())?;
        harness
            .local_fs
            .write_bytes(&rec.object_key, svg_payload)
            .await?;
        harness
            .local_fs
            .write_bytes(&thumb_key, VALID_JPEG_BYTES)
            .await?;

        // Act
        let comp_req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/media/{media_id}/complete"))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())?;
        let (st, body) = read_json(harness.app.oneshot(comp_req).await?).await?;

        // Assert
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(body["error_code"], ErrorCode::InvalidInput.as_str());
        assert!(
            harness
                .local_fs
                .head_object(&rec.object_key)
                .await?
                .is_none()
        );
        assert!(harness.local_fs.head_object(&thumb_key).await?.is_none());
        assert_eq!(
            harness
                .repo
                .quota_used(user_id, harness.clock.now_utc().date_naive())
                .await,
            main_len + thumb_len
        );
        Ok(())
    }

    #[tokio::test]
    async fn full_local_stream_upload_idempotent_complete_range_download_and_410_media_expired()
    -> TestResult {
        // Arrange
        let harness = build_local_harness()?;
        let (uploader, peer, outsider, conv_id) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        harness.repo.add_member(conv_id, uploader, "OWNER").await;
        harness.repo.add_member(conv_id, peer, "MEMBER").await;
        let uploader_jwt = issue_token(&harness.jwt, &harness.clock, uploader)?;
        let peer_jwt = issue_token(&harness.jwt, &harness.clock, peer)?;
        let outsider_jwt = issue_token(&harness.jwt, &harness.clock, outsider)?;

        let main_len = u64::try_from(VALID_PNG_BYTES.len())?;
        let thumb_len = u64::try_from(VALID_JPEG_BYTES.len())?;
        let media_id =
            presign_image_with_thumb(&harness.app, &uploader_jwt, conv_id, main_len, thumb_len)
                .await?;

        // Act 1: PUT upload-stream for main and thumbnail
        let up_main = Request::builder()
            .method(Method::PUT)
            .uri(format!("/api/v1/media/{media_id}/upload-stream"))
            .header(header::AUTHORIZATION, format!("Bearer {uploader_jwt}"))
            .header(header::CONTENT_LENGTH, main_len.to_string())
            .body(Body::from(VALID_PNG_BYTES))?;
        assert_eq!(
            harness.app.clone().oneshot(up_main).await?.status(),
            StatusCode::OK
        );

        let up_thumb = Request::builder()
            .method(Method::PUT)
            .uri(format!(
                "/api/v1/media/{media_id}/upload-stream?part=thumbnail"
            ))
            .header(header::AUTHORIZATION, format!("Bearer {uploader_jwt}"))
            .header(header::CONTENT_LENGTH, thumb_len.to_string())
            .body(Body::from(VALID_JPEG_BYTES))?;
        assert_eq!(
            harness.app.clone().oneshot(up_thumb).await?.status(),
            StatusCode::OK
        );

        // Act 2: Complete twice (idempotent 200 OK)
        let comp_1 = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/media/{media_id}/complete"))
            .header(header::AUTHORIZATION, format!("Bearer {uploader_jwt}"))
            .body(Body::empty())?;
        let (comp_st_1, comp_json_1) =
            read_json(harness.app.clone().oneshot(comp_1).await?).await?;

        let comp_2 = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/media/{media_id}/complete"))
            .header(header::AUTHORIZATION, format!("Bearer {uploader_jwt}"))
            .body(Body::empty())?;
        let (comp_st_2, _) = read_json(harness.app.clone().oneshot(comp_2).await?).await?;

        // Act 3: Outsider denied 403; Peer downloads Range bytes=0-7 with nosniff header
        let idor_dl = Request::builder()
            .method(Method::GET)
            .uri(format!("/api/v1/media/{media_id}/download-url"))
            .header(header::AUTHORIZATION, format!("Bearer {outsider_jwt}"))
            .body(Body::empty())?;
        let (idor_st, _) = read_json(harness.app.clone().oneshot(idor_dl).await?).await?;

        let range_req = Request::builder()
            .method(Method::GET)
            .uri(format!("/api/v1/media/{media_id}/stream"))
            .header(header::AUTHORIZATION, format!("Bearer {peer_jwt}"))
            .header(header::RANGE, "bytes=0-7")
            .body(Body::empty())?;
        let range_resp = harness.app.clone().oneshot(range_req).await?;
        let range_st = range_resp.status();
        let nosniff = range_resp
            .headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let range_bytes = axum::body::to_bytes(range_resp.into_body(), 1024).await?;

        // Act 4: Mark EXPIRED -> download-url returns 410 GONE (`MEDIA_EXPIRED`)
        harness.repo.set_status(media_id, "EXPIRED").await;
        let expired_dl = Request::builder()
            .method(Method::GET)
            .uri(format!("/api/v1/media/{media_id}/download-url"))
            .header(header::AUTHORIZATION, format!("Bearer {peer_jwt}"))
            .body(Body::empty())?;
        let (exp_st, exp_json) = read_json(harness.app.oneshot(expired_dl).await?).await?;

        // Assert
        assert_eq!(comp_st_1, StatusCode::OK);
        assert_eq!(comp_st_2, StatusCode::OK);
        assert_eq!(comp_json_1["detected_mime"], "image/png");
        assert_eq!(idor_st, StatusCode::FORBIDDEN);
        assert_eq!(range_st, StatusCode::PARTIAL_CONTENT);
        assert_eq!(nosniff.as_deref(), Some("nosniff"));
        assert_eq!(
            range_bytes.as_ref(),
            VALID_PNG_BYTES.get(0..8).unwrap_or(&[])
        );
        assert_eq!(exp_st, StatusCode::GONE);
        assert_eq!(exp_json["error_code"], ErrorCode::MediaExpired.as_str());
        Ok(())
    }

    #[tokio::test]
    async fn s3_download_url_signs_only_sigv4_disposition_and_content_type_without_nosniff()
    -> TestResult {
        // Arrange
        let start = Utc
            .with_ymd_and_hms(2026, 11, 22, 12, 0, 0)
            .single()
            .ok_or_else(|| "invalid UTC date".to_owned())?;
        let clock = Arc::new(FixedClock::new(start));
        let codec = Arc::new(Ed25519JwtCodec::from_seed(
            [52_u8; 32],
            "chat-server",
            "chat-client",
        ));
        let jwt = AuthJwtState::new(
            codec,
            Arc::new(MokaSessionRevocationCache::default()),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        );
        let s3 = Arc::new(S3PresignedStorage::new(&S3StorageConfig {
            endpoint: "http://127.0.0.1:9000".to_owned(),
            region: "us-east-1".to_owned(),
            bucket: "chat-media".to_owned(),
            access_key_id: chat_common::security::Redacted::new("minioadmin".to_owned()),
            secret_access_key: chat_common::security::Redacted::new("minioadmin".to_owned()),
            path_style: true,
        })?);
        let repo = Arc::new(InMemoryMediaRepository::new());
        let user_id = Uuid::now_v7();
        let conv_id = Uuid::now_v7();
        repo.add_member(conv_id, user_id, "MEMBER").await;
        let media_id = Uuid::now_v7();
        repo.insert_media_object(&super::NewMediaObject {
            id: media_id,
            usage_scope: MediaUsageScope::Message,
            conversation_id: Some(conv_id),
            uploader_id: user_id,
            storage_backend: chat_common::storage::StorageBackendKind::S3R2,
            object_key: format!("msg/2026-11-22/{media_id}"),
            thumbnail_object_key: None,
            file_name: "report.pdf".to_owned(),
            declared_size_bytes: 128,
            sha256_hex: "e".repeat(64),
            media_kind: super::MediaKindDto::File,
            width: None,
            height: None,
            expires_at: Some(start + chrono::Duration::days(14)),
            created_at: start,
        })
        .await?;
        repo.mark_ready(media_id, "application/pdf", 128, start)
            .await?;

        let breaker = Arc::new(CircuitBreaker::with_clock(
            CircuitBreakerConfig::default_for(ExternalService::ObjectStorage),
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        )?);
        let media = MediaState {
            repo: Arc::clone(&repo) as Arc<_>,
            storage: s3,
            local_fs: None,
            storage_breaker: breaker,
            config_store: Arc::new(RuntimeConfigStore::new(RuntimeConfig::default())?),
            rate_limiter: Arc::new(RateLimitState::new()),
            disk_probe: Arc::new(NoopDiskUsageProbe),
            clock: Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
            public_base_url: "https://chat.local".to_owned(),
        };
        let app = router().with_state(TestState {
            media,
            jwt: jwt.clone(),
        });
        let token = issue_token(&jwt, &clock, user_id)?;

        // Act
        let req = Request::builder()
            .method(Method::GET)
            .uri(format!("/api/v1/media/{media_id}/download-url"))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())?;
        let (st, json) = read_json(app.oneshot(req).await?).await?;
        let url = json["download_url"]
            .as_str()
            .ok_or_else(|| "missing download_url".to_owned())?;

        // Assert
        assert_eq!(st, StatusCode::OK);
        assert!(url.contains("response-content-disposition="));
        assert!(url.contains("response-content-type="));
        assert!(url.contains("X-Amz-Signature="));
        assert!(!url.to_ascii_lowercase().contains("x-content-type-options"));
        Ok(())
    }
}
