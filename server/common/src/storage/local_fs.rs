//! `LocalFsStorage` fallback adapter for dev/test/self-host without S3 (`ADR-003`).

use std::path::PathBuf;

use async_trait::async_trait;
use tokio::fs;
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _, SeekFrom};

use super::{
    ObjectHeadInfo, ObjectStorage, PresignedDownloadRequest, PresignedUpload,
    PresignedUploadRequest, StorageBackendKind, validate_object_key,
};
use crate::error::AppError;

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
