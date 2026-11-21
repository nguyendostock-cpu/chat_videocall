//! `ObjectStorage` abstraction with `S3PresignedStorage` (`rusty-s3` `SigV4`) and `LocalFsStorage`.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::RANGE;
use rusty_s3::actions::{DeleteObject, GetObject, HeadObject, PutObject, S3Action as _};
use rusty_s3::{Bucket, Credentials, UrlStyle};
use tokio::fs;
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _, SeekFrom};
use url::Url;

use crate::error::AppError;
use crate::security::Redacted;

/// Default presigned URL TTL (5 minutes = 300s, `ADR-003`).
pub const DEFAULT_PRESIGN_TTL_SECS: u64 = 300;
/// Explicit connect timeout for outbound S3/R2 HTTP calls (`<= 5s`).
const S3_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Explicit total request timeout for outbound S3/R2 metadata/range calls (`<= 10s`).
const S3_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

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

/// Configuration for `S3PresignedStorage` (Cloudflare R2, `MinIO`, AWS S3).
#[derive(Clone)]
pub struct S3StorageConfig {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key_id: Redacted<String>,
    pub secret_access_key: Redacted<String>,
    pub path_style: bool,
}

impl fmt::Debug for S3StorageConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3StorageConfig")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &self.secret_access_key)
            .field("path_style", &self.path_style)
            .finish()
    }
}

/// Lightweight S3/R2/`MinIO` adapter backed by `rusty-s3` `SigV4` + `reqwest` (`rustls`).
pub struct S3PresignedStorage {
    bucket: Bucket,
    credentials: Credentials,
    http: reqwest::Client,
}

impl fmt::Debug for S3PresignedStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3PresignedStorage")
            .field("bucket", &self.bucket.name())
            .field("region", &self.bucket.region())
            .finish_non_exhaustive()
    }
}

impl S3PresignedStorage {
    /// Creates a new S3/R2 presigned storage adapter.
    pub fn new(config: &S3StorageConfig) -> Result<Self, AppError> {
        let endpoint_url = Url::parse(&config.endpoint).map_err(|err| AppError::InvalidInput {
            message: format!("invalid S3 endpoint URL: {err}"),
        })?;
        let style = if config.path_style {
            UrlStyle::Path
        } else {
            UrlStyle::VirtualHost
        };
        let bucket = Bucket::new(
            endpoint_url,
            style,
            config.bucket.clone(),
            config.region.clone(),
        )
        .map_err(|err| AppError::InvalidInput {
            message: format!("invalid S3 bucket configuration: {err}"),
        })?;
        let credentials = Credentials::new(
            config.access_key_id.expose().clone(),
            config.secret_access_key.expose().clone(),
        );
        let http = reqwest::Client::builder()
            .connect_timeout(S3_CONNECT_TIMEOUT)
            .timeout(S3_REQUEST_TIMEOUT)
            .build()
            .map_err(|err| AppError::Internal(Box::new(err)))?;
        Ok(Self {
            bucket,
            credentials,
            http,
        })
    }
}

#[async_trait]
impl ObjectStorage for S3PresignedStorage {
    fn backend_kind(&self) -> StorageBackendKind {
        StorageBackendKind::S3R2
    }

    async fn presign_put(&self, req: &PresignedUploadRequest) -> Result<PresignedUpload, AppError> {
        validate_object_key(&req.object_key)?;
        let action = PutObject::new(&self.bucket, Some(&self.credentials), &req.object_key);
        let ttl = Duration::from_secs(req.expires_in_secs.clamp(60, 900));
        let signed_url = action.sign(ttl);
        Ok(PresignedUpload {
            url: signed_url.to_string(),
            required_headers: vec![
                ("Content-Length".to_owned(), req.content_length.to_string()),
                ("x-amz-content-sha256".to_owned(), req.sha256_hex.clone()),
            ],
            expires_in_secs: ttl.as_secs(),
        })
    }

    async fn presign_get(&self, req: &PresignedDownloadRequest) -> Result<String, AppError> {
        validate_object_key(&req.object_key)?;
        let mut action = GetObject::new(&self.bucket, Some(&self.credentials), &req.object_key);
        let disposition =
            build_content_disposition(&req.file_name, &req.content_type, req.allow_inline);
        // HRK-G2-01: Sign ONLY AWS SigV4-compliant response override query params.
        // `X-Content-Type-Options: nosniff` is enforced via R2/MinIO Bucket Response Header Rules.
        action
            .query_mut()
            .insert("response-content-disposition", disposition);
        action
            .query_mut()
            .insert("response-content-type", req.content_type.clone());
        let ttl = Duration::from_secs(req.expires_in_secs.clamp(60, 900));
        Ok(action.sign(ttl).to_string())
    }

    async fn head_object(&self, object_key: &str) -> Result<Option<ObjectHeadInfo>, AppError> {
        validate_object_key(object_key)?;
        let action = HeadObject::new(&self.bucket, Some(&self.credentials), object_key);
        let url = action.sign(Duration::from_secs(60));
        let resp = self
            .http
            .head(url)
            .send()
            .await
            .map_err(|_| AppError::ExternalUnavailable { service: "s3" })?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(AppError::ExternalUnavailable { service: "s3" });
        }
        let content_length = resp
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|val| val.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        Ok(Some(ObjectHeadInfo { content_length }))
    }

    async fn read_range(
        &self,
        object_key: &str,
        start: u64,
        end_inclusive: u64,
    ) -> Result<Vec<u8>, AppError> {
        validate_object_key(object_key)?;
        if end_inclusive < start {
            return Err(AppError::InvalidInput {
                message: "invalid byte range".to_owned(),
            });
        }
        let action = GetObject::new(&self.bucket, Some(&self.credentials), object_key);
        let url = action.sign(Duration::from_secs(60));
        let range_header = format!("bytes={start}-{end_inclusive}");
        let resp = self
            .http
            .get(url)
            .header(RANGE, range_header)
            .send()
            .await
            .map_err(|_| AppError::ExternalUnavailable { service: "s3" })?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(AppError::MediaExpired);
        }
        if !resp.status().is_success() {
            return Err(AppError::ExternalUnavailable { service: "s3" });
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|_| AppError::ExternalUnavailable { service: "s3" })?;
        Ok(bytes.to_vec())
    }

    async fn delete_objects(&self, object_keys: &[String]) -> Result<(), AppError> {
        for key in object_keys {
            validate_object_key(key)?;
            let action = DeleteObject::new(&self.bucket, Some(&self.credentials), key);
            let url = action.sign(Duration::from_secs(60));
            let resp = self
                .http
                .delete(url)
                .send()
                .await
                .map_err(|_| AppError::ExternalUnavailable { service: "s3" })?;
            if !resp.status().is_success() && resp.status() != reqwest::StatusCode::NOT_FOUND {
                return Err(AppError::ExternalUnavailable { service: "s3" });
            }
        }
        Ok(())
    }
}

/// Local filesystem fallback adapter for dev/test/self-host without S3 (`ADR-003`).
#[derive(Debug, Clone)]
pub struct LocalFsStorage {
    root_dir: PathBuf,
    public_base_url: String,
}

impl LocalFsStorage {
    /// Creates a local storage adapter rooted at `root_dir`.
    #[must_use]
    pub fn new(root_dir: impl Into<PathBuf>, public_base_url: impl Into<String>) -> Self {
        Self {
            root_dir: root_dir.into(),
            public_base_url: public_base_url.into().trim_end_matches('/').to_owned(),
        }
    }

    /// Resolves a validated `object_key` safely underneath `root_dir`.
    pub fn resolve_path(&self, object_key: &str) -> Result<PathBuf, AppError> {
        validate_object_key(object_key)?;
        Ok(self.root_dir.join(object_key))
    }

    /// Writes bytes directly to a validated `object_key` (creating parent directories as needed).
    pub async fn write_bytes(&self, object_key: &str, data: &[u8]) -> Result<(), AppError> {
        let target = self.resolve_path(object_key)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
        }
        fs::write(&target, data)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(())
    }
}

#[async_trait]
impl ObjectStorage for LocalFsStorage {
    fn backend_kind(&self) -> StorageBackendKind {
        StorageBackendKind::LocalFs
    }

    async fn presign_put(&self, req: &PresignedUploadRequest) -> Result<PresignedUpload, AppError> {
        validate_object_key(&req.object_key)?;
        let ttl = req.expires_in_secs.clamp(60, 900);
        let url = format!(
            "{}/api/v1/media/upload-stream/{}",
            self.public_base_url, req.object_key
        );
        Ok(PresignedUpload {
            url,
            required_headers: vec![
                ("Content-Length".to_owned(), req.content_length.to_string()),
                ("x-content-sha256".to_owned(), req.sha256_hex.clone()),
            ],
            expires_in_secs: ttl,
        })
    }

    async fn presign_get(&self, req: &PresignedDownloadRequest) -> Result<String, AppError> {
        validate_object_key(&req.object_key)?;
        Ok(format!(
            "{}/api/v1/media/stream/{}",
            self.public_base_url, req.object_key
        ))
    }

    async fn head_object(&self, object_key: &str) -> Result<Option<ObjectHeadInfo>, AppError> {
        let target = self.resolve_path(object_key)?;
        match fs::metadata(&target).await {
            Ok(meta) => Ok(Some(ObjectHeadInfo {
                content_length: meta.len(),
            })),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(AppError::Storage(Box::new(err))),
        }
    }

    async fn read_range(
        &self,
        object_key: &str,
        start: u64,
        end_inclusive: u64,
    ) -> Result<Vec<u8>, AppError> {
        if end_inclusive < start {
            return Err(AppError::InvalidInput {
                message: "invalid byte range".to_owned(),
            });
        }
        let target = self.resolve_path(object_key)?;
        let mut file = match fs::File::open(&target).await {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(AppError::MediaExpired);
            }
            Err(err) => return Err(AppError::Storage(Box::new(err))),
        };
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        let max_len = end_inclusive.saturating_sub(start).saturating_add(1);
        let mut buf = Vec::new();
        file.take(max_len)
            .read_to_end(&mut buf)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
        Ok(buf)
    }

    async fn delete_objects(&self, object_keys: &[String]) -> Result<(), AppError> {
        for key in object_keys {
            let target = self.resolve_path(key)?;
            match fs::remove_file(&target).await {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(AppError::Storage(Box::new(err))),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::{
        DEFAULT_PRESIGN_TTL_SECS, LocalFsStorage, ObjectStorage, PresignedDownloadRequest,
        PresignedUploadRequest, S3PresignedStorage, S3StorageConfig, StorageBackendKind,
        build_content_disposition,
    };
    use crate::error::AppError;
    use crate::security::Redacted;

    #[tokio::test]
    async fn s3_presign_get_signs_only_sigv4_compliant_response_params() {
        // Arrange
        let storage = S3PresignedStorage::new(&S3StorageConfig {
            endpoint: "http://127.0.0.1:9000".to_owned(),
            region: "us-east-1".to_owned(),
            bucket: "chat-media".to_owned(),
            access_key_id: Redacted::new("minioadmin".to_owned()),
            secret_access_key: Redacted::new("minioadmin".to_owned()),
            path_style: true,
        })
        .expect("s3 storage init");

        // Act
        let url = storage
            .presign_get(&PresignedDownloadRequest {
                object_key: "msg/2026-11-22/abc.png".to_owned(),
                file_name: "photo.png".to_owned(),
                content_type: "image/png".to_owned(),
                allow_inline: true,
                expires_in_secs: DEFAULT_PRESIGN_TTL_SECS,
            })
            .await
            .expect("presign_get");

        // Assert
        assert_eq!(storage.backend_kind(), StorageBackendKind::S3R2);
        assert!(url.contains("response-content-disposition="));
        assert!(url.contains("response-content-type="));
        assert!(url.contains("X-Amz-Signature="));
        assert!(!url.to_ascii_lowercase().contains("x-content-type-options"));
    }

    #[tokio::test]
    async fn s3_presign_put_includes_content_length_and_sha256_headers() {
        // Arrange
        let storage = S3PresignedStorage::new(&S3StorageConfig {
            endpoint: "http://127.0.0.1:9000".to_owned(),
            region: "auto".to_owned(),
            bucket: "chat-media".to_owned(),
            access_key_id: Redacted::new("key".to_owned()),
            secret_access_key: Redacted::new("secret".to_owned()),
            path_style: true,
        })
        .expect("s3 storage init");

        // Act
        let upload = storage
            .presign_put(&PresignedUploadRequest {
                object_key: "msg/2026-11-22/file.bin".to_owned(),
                content_length: 1024,
                sha256_hex: "0".repeat(64),
                expires_in_secs: 300,
            })
            .await
            .expect("presign_put");

        // Assert
        assert!(upload.url.contains("X-Amz-Signature="));
        assert!(
            upload
                .required_headers
                .iter()
                .any(|(k, v)| k == "Content-Length" && v == "1024")
        );
        assert!(
            upload
                .required_headers
                .iter()
                .any(|(k, _)| k == "x-amz-content-sha256")
        );
    }

    #[test]
    fn content_disposition_forces_attachment_for_non_whitelisted_mime() {
        // Arrange & Act
        let html = build_content_disposition("evil\".html", "text/html", true);
        let svg = build_content_disposition("icon.svg", "image/svg+xml", true);
        let png = build_content_disposition("pic.png", "image/png", true);

        // Assert
        assert_eq!(html, "attachment; filename=\"evil.html\"");
        assert_eq!(svg, "attachment; filename=\"icon.svg\"");
        assert_eq!(png, "inline; filename=\"pic.png\"");
    }

    #[tokio::test]
    async fn local_fs_storage_roundtrip_and_path_traversal_defense() {
        // Arrange
        let dir = tempdir().expect("tempdir");
        let storage = LocalFsStorage::new(dir.path(), "https://chat.local");
        let key = "msg/2026-11-22/sample.bin";
        storage
            .write_bytes(key, b"0123456789abcdef")
            .await
            .expect("write");

        // Act
        let head = storage
            .head_object(key)
            .await
            .expect("head")
            .expect("exists");
        let first_8 = storage.read_range(key, 0, 7).await.expect("range");
        storage
            .delete_objects(&[key.to_owned()])
            .await
            .expect("delete");
        let after_delete = storage.head_object(key).await.expect("head after delete");
        let traversal = storage.head_object("../escape.txt").await;

        // Assert
        assert_eq!(storage.backend_kind(), StorageBackendKind::LocalFs);
        assert_eq!(head.content_length, 16);
        assert_eq!(first_8, b"01234567");
        assert!(after_delete.is_none());
        assert!(matches!(traversal, Err(AppError::InvalidInput { .. })));
    }
}
