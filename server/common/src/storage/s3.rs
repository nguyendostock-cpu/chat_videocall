//! `S3PresignedStorage` adapter (`rusty-s3` `SigV4` + `reqwest` `rustls`).

use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::RANGE;
use rusty_s3::actions::{DeleteObject, GetObject, HeadObject, PutObject, S3Action as _};
use rusty_s3::{Bucket, Credentials, UrlStyle};
use url::Url;

use super::{
    ObjectHeadInfo, ObjectStorage, PresignedDownloadRequest, PresignedUpload,
    PresignedUploadRequest, StorageBackendKind, build_content_disposition, validate_object_key,
};
use crate::error::AppError;
use crate::security::Redacted;

/// Explicit connect timeout for outbound S3/R2 HTTP calls (`<= 5s`).
const S3_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Explicit total request timeout for outbound S3/R2 metadata/range calls (`<= 10s`).
const S3_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Configuration for `S3PresignedStorage` (Cloudflare R2, `MinIO`, AWS S3).
#[derive(Clone)]
pub struct S3StorageConfig {
    pub endpoint: String,
    pub public_endpoint: Option<String>,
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
            .field("public_endpoint", &self.public_endpoint)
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
    internal_bucket: Bucket,
    public_bucket: Option<Bucket>,
    credentials: Credentials,
    http: reqwest::Client,
}

impl fmt::Debug for S3PresignedStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3PresignedStorage")
            .field("bucket", &self.internal_bucket.name())
            .field("region", &self.internal_bucket.region())
            .field("has_public_endpoint", &self.public_bucket.is_some())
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
        let internal_bucket = Bucket::new(
            endpoint_url,
            style,
            config.bucket.clone(),
            config.region.clone(),
        )
        .map_err(|err| AppError::InvalidInput {
            message: format!("invalid S3 bucket configuration: {err}"),
        })?;
        let public_bucket = match config
            .public_endpoint
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(raw_public_endpoint) => {
                let public_url =
                    Url::parse(raw_public_endpoint).map_err(|err| AppError::InvalidInput {
                        message: format!("invalid S3 public endpoint URL: {err}"),
                    })?;
                let bucket = Bucket::new(
                    public_url,
                    style,
                    config.bucket.clone(),
                    config.region.clone(),
                )
                .map_err(|err| AppError::InvalidInput {
                    message: format!("invalid S3 public bucket configuration: {err}"),
                })?;
                Some(bucket)
            }
            None => None,
        };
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
            internal_bucket,
            public_bucket,
            credentials,
            http,
        })
    }

    fn signing_bucket(&self) -> &Bucket {
        self.public_bucket.as_ref().unwrap_or(&self.internal_bucket)
    }
}

#[async_trait]
impl ObjectStorage for S3PresignedStorage {
    fn backend_kind(&self) -> StorageBackendKind {
        StorageBackendKind::S3R2
    }

    async fn presign_put(&self, req: &PresignedUploadRequest) -> Result<PresignedUpload, AppError> {
        validate_object_key(&req.object_key)?;
        let content_sha256 = resolve_content_sha256(&req.sha256_hex)?;
        let content_length = req.content_length.to_string();
        let mut action = PutObject::new(
            self.signing_bucket(),
            Some(&self.credentials),
            &req.object_key,
        );
        action
            .headers_mut()
            .insert("content-length", &content_length);
        action
            .headers_mut()
            .insert("x-amz-content-sha256", &content_sha256);
        let ttl = Duration::from_secs(req.expires_in_secs.clamp(60, 900));
        let signed_url = action.sign(ttl);
        Ok(PresignedUpload {
            url: signed_url.to_string(),
            required_headers: vec![
                ("Content-Length".to_owned(), content_length),
                ("x-amz-content-sha256".to_owned(), content_sha256),
            ],
            expires_in_secs: ttl.as_secs(),
        })
    }

    async fn presign_get(&self, req: &PresignedDownloadRequest) -> Result<String, AppError> {
        validate_object_key(&req.object_key)?;
        let mut action = GetObject::new(
            self.signing_bucket(),
            Some(&self.credentials),
            &req.object_key,
        );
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
        let action = HeadObject::new(&self.internal_bucket, Some(&self.credentials), object_key);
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
        let action = GetObject::new(&self.internal_bucket, Some(&self.credentials), object_key);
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
            let action = DeleteObject::new(&self.internal_bucket, Some(&self.credentials), key);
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

fn resolve_content_sha256(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed == "UNSIGNED-PAYLOAD" {
        return Ok("UNSIGNED-PAYLOAD".to_owned());
    }
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(trimmed.to_ascii_lowercase());
    }
    Err(AppError::InvalidInput {
        message: "sha256_hex must be a 64-character hexadecimal string or UNSIGNED-PAYLOAD"
            .to_owned(),
    })
}
