//! DTOs, constants and Parse-Don't-Validate inputs for `/api/v1/media/*` (`WP-06`, `US-012`).

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::storage::StorageBackendKind;

use super::domain::validate_presign_input;

/// Maximum avatar size in bytes (5 MiB, `database-design.md` §1.4).
pub const MAX_AVATAR_BYTES: u64 = 5_242_880;
/// Maximum thumbnail size in bytes (512 KiB, `HRK-G2-01`).
pub const MAX_THUMBNAIL_BYTES: u64 = 524_288;
/// Maximum AEAD framing and tag overhead for encrypted main attachments (16 KiB, `HRK-W51-04`).
pub const AEAD_MAX_OVERHEAD_BYTES: u64 = 16 * 1024;
/// Maximum AEAD framing and tag overhead for encrypted thumbnails (1 KiB, `HRK-W51-04`).
pub const AEAD_THUMB_MAX_OVERHEAD_BYTES: u64 = 1_024;
/// Maximum allowed image width/height (anti Image Decompression Bomb).
pub const MAX_IMAGE_DIMENSION: u32 = 8_192;
/// Magic Bytes peek upper bound (`Range: bytes=0-8191`, `8 KiB`).
pub const MAGIC_BYTES_RANGE_END: u64 = 8_191;
/// Hard streaming buffer chunk size for `LocalFsStorage` (`<= 64 KiB`, `ADR-003`).
pub const LOCAL_STREAM_CHUNK_BYTES: usize = 64 * 1024;
/// Disk utilization ceiling (`50%` SSD) above which `LocalFsStorage` refuses new uploads.
pub const MAX_LOCAL_DISK_USAGE_PCT: f64 = 50.0;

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
    #[serde(default)]
    pub is_encrypted: bool,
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
    pub sha256_hex: Option<String>,
    pub thumbnail_sha256_hex: Option<String>,
    pub is_encrypted: bool,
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
    pub thumbnail_sha256_hex: Option<String>,
    pub media_kind: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub status: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub idempotency_key: Option<String>,
    pub is_encrypted: bool,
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
    pub thumbnail_sha256_hex: Option<String>,
    pub media_kind: MediaKindDto,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub idempotency_key: Option<String>,
    pub is_encrypted: bool,
}

/// Validated presign upload metadata parsed at the HTTP boundary (`Parse, Don't Validate`).
#[derive(Debug, Clone)]
pub(crate) struct ValidatedPresignMeta {
    pub(crate) file_name: String,
    pub(crate) sha256_hex: String,
    pub(crate) thumbnail_sha256_hex: Option<String>,
    pub(crate) total_reserved_bytes: u64,
}

impl ValidatedPresignMeta {
    pub(crate) fn parse(req: &PresignUploadRequest) -> Result<Self, AppError> {
        validate_presign_input(req)
    }
}
