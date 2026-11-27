//! `ObjectStorage` abstraction with `S3PresignedStorage` (`rusty-s3` `SigV4`) and `LocalFsStorage`.

use std::fmt;
use std::path::{Component, Path};

use async_trait::async_trait;

use crate::error::AppError;

mod local_fs;
mod s3;
mod s3_sigv4;

pub use local_fs::LocalFsStorage;
pub use s3::{S3PresignedStorage, S3StorageConfig};

/// Default presigned URL TTL (5 minutes = 300s, `ADR-003`).
pub const DEFAULT_PRESIGN_TTL_SECS: u64 = 300;

/// Storage backend discriminator persisted in `media_objects.storage_backend`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageBackendKind {
    S3R2,
    LocalFs,
}

impl StorageBackendKind {
    /// Database string representation matching `chk_media_objects_backend`.
    #[must_use]
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::S3R2 => "S3_R2",
            Self::LocalFs => "LOCAL_FS",
        }
    }
}

/// Parameters required to issue a short-lived upload URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresignedUploadRequest {
    pub object_key: String,
    pub content_length: u64,
    pub sha256_hex: String,
    pub expires_in_secs: u64,
}

/// Presigned upload descriptor returned to the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresignedUpload {
    pub url: String,
    pub required_headers: Vec<(String, String)>,
    pub expires_in_secs: u64,
}

/// Parameters required to issue a short-lived download URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresignedDownloadRequest {
    pub object_key: String,
    pub file_name: String,
    pub content_type: String,
    pub allow_inline: bool,
    pub expires_in_secs: u64,
}

/// Metadata returned by `HEAD` against an uploaded object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectHeadInfo {
    pub content_length: u64,
}

/// Pluggable Object Storage contract (`ADR-003`, `G1-D2`).
#[async_trait]
pub trait ObjectStorage: Send + Sync + fmt::Debug {
    /// Returns whether this adapter targets S3/R2 or local filesystem.
    fn backend_kind(&self) -> StorageBackendKind;

    /// Generates a short-lived upload URL (`PUT`).
    async fn presign_put(&self, req: &PresignedUploadRequest) -> Result<PresignedUpload, AppError>;

    /// Generates a short-lived download URL (`GET`).
    async fn presign_get(&self, req: &PresignedDownloadRequest) -> Result<String, AppError>;

    /// Queries object existence and actual byte length via `HEAD`.
    async fn head_object(&self, object_key: &str) -> Result<Option<ObjectHeadInfo>, AppError>;

    /// Reads an inclusive byte range (`[start..=end_inclusive]`) for Magic Bytes validation.
    async fn read_range(
        &self,
        object_key: &str,
        start: u64,
        end_inclusive: u64,
    ) -> Result<Vec<u8>, AppError>;

    /// Deletes a batch of object keys (main + thumbnail) idempotently.
    async fn delete_objects(&self, object_keys: &[String]) -> Result<(), AppError>;
}

/// Builds a safe `Content-Disposition` header value.
///
/// Only strictly whitelisted raster image MIME types (`image/jpeg`, `image/png`, `image/webp`)
/// may use `inline`; every other MIME type is forced to `attachment`.
#[must_use]
pub fn build_content_disposition(
    file_name: &str,
    content_type: &str,
    allow_inline: bool,
) -> String {
    let is_safe_inline_mime = matches!(content_type, "image/jpeg" | "image/png" | "image/webp");
    let disposition = if allow_inline && is_safe_inline_mime {
        "inline"
    } else {
        "attachment"
    };
    let sanitized: String = file_name
        .chars()
        .filter(|ch| !matches!(ch, '"' | '\\' | '\r' | '\n' | '\0'))
        .take(180)
        .collect();
    let safe_name = if sanitized.is_empty() {
        "download.bin"
    } else {
        sanitized.as_str()
    };
    format!("{disposition}; filename=\"{safe_name}\"")
}

/// Validates an object key to prevent path traversal or empty segments.
pub fn validate_object_key(object_key: &str) -> Result<(), AppError> {
    if object_key.is_empty()
        || object_key.len() > 512
        || object_key.starts_with('/')
        || object_key.contains('\\')
        || object_key.contains('\0')
    {
        return Err(AppError::InvalidInput {
            message: "invalid object key".to_owned(),
        });
    }
    let path = Path::new(object_key);
    for component in path.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(AppError::InvalidInput {
                message: "object key contains forbidden path segment".to_owned(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
