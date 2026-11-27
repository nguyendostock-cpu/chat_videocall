//! Media Presign / Complete / Download URL REST endpoints & DTOs (`US-012`, Wave 5.2 `M2`).

use std::collections::HashMap;

use reqwest::Method;
use serde::{Deserialize, Deserializer, Serialize};

use crate::media::transfer::validation::validate_media_id;
use crate::transport::TransportError;

use super::HttpClient;

/// Media object usage scope (`MESSAGE` 14d TTL vs. `AVATAR` persistent).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MediaUsageScope {
    Message,
    Avatar,
}

/// `POST /api/v1/media/presign-upload`.
#[derive(Debug, Clone, Serialize)]
pub struct PresignMediaUploadRequest {
    pub usage_scope: MediaUsageScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    pub file_name: String,
    pub declared_size_bytes: u64,
    pub media_kind: String,
    pub sha256_hex: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    pub has_thumbnail: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_sha256_hex: Option<String>,
    pub is_encrypted: bool,
}

/// `POST /api/v1/media/presign-upload` response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PresignMediaUploadResponse {
    pub media_id: String,
    pub storage_backend: String,
    pub upload_method: String,
    pub upload_url: String,
    #[serde(default, deserialize_with = "deserialize_null_map")]
    pub required_headers: HashMap<String, String>,
    #[serde(default)]
    pub thumbnail_upload_url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_map")]
    pub thumbnail_required_headers: HashMap<String, String>,
    pub expires_at: String,
}

/// `POST /api/v1/media/{id}/complete` response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CompleteMediaResponse {
    pub media_id: String,
    pub status: String,
    pub detected_mime: String,
    pub actual_size_bytes: u64,
    #[serde(default)]
    pub expires_at: Option<String>,
}

/// `GET /api/v1/media/{id}/download-url` response.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MediaDownloadUrlResponse {
    pub download_url: String,
    #[serde(default)]
    pub thumbnail_download_url: Option<String>,
    pub detected_mime: String,
    pub file_name: String,
    pub actual_size_bytes: u64,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub sha256_hex: Option<String>,
    #[serde(default)]
    pub thumbnail_sha256_hex: Option<String>,
    #[serde(default)]
    pub is_encrypted: bool,
}

impl HttpClient {
    /// `POST /api/v1/media/presign-upload`.
    pub async fn presign_media_upload(
        &self,
        req: &PresignMediaUploadRequest,
        idempotency_key: &str,
    ) -> Result<PresignMediaUploadResponse, TransportError> {
        self.send_json_authed(
            Method::POST,
            "/api/v1/media/presign-upload",
            Some(req),
            Some(idempotency_key),
        )
        .await
    }

    /// `POST /api/v1/media/{media_id}/complete`.
    pub async fn complete_media_upload(
        &self,
        media_id: &str,
    ) -> Result<CompleteMediaResponse, TransportError> {
        validate_media_id(media_id)?;
        let path = format!("/api/v1/media/{media_id}/complete");
        self.send_json_authed(Method::POST, &path, Option::<&()>::None, None)
            .await
    }

    /// `GET /api/v1/media/{media_id}/download-url`.
    pub async fn get_media_download_url(
        &self,
        media_id: &str,
    ) -> Result<MediaDownloadUrlResponse, TransportError> {
        validate_media_id(media_id)?;
        let path = format!("/api/v1/media/{media_id}/download-url");
        self.send_json_authed(Method::GET, &path, Option::<&()>::None, None)
            .await
    }
}

fn deserialize_null_map<'de, D>(deserializer: D) -> Result<HashMap<String, String>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<HashMap<String, String>>::deserialize(deserializer)?.unwrap_or_default())
}
