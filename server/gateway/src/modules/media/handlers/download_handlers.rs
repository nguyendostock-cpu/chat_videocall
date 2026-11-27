//! `GET /api/v1/media/{media_id}/download-url` handler & media download authorization (`G1-D2`).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::storage::{
    DEFAULT_PRESIGN_TTL_SECS, PresignedDownloadRequest, StorageBackendKind,
};

use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::RateLimitBucket;

use super::super::domain::build_local_stream_url;
use super::super::types::{DownloadUrlResponse, MediaObjectRecord, MediaUsageScope};
use super::MediaState;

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

    let record =
        authorize_media_download(&state, principal.user_id, media_id, state.clock.now_utc())
            .await
            .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let detected_mime = if record.is_encrypted {
        "application/octet-stream".to_owned()
    } else {
        record
            .detected_mime
            .clone()
            .unwrap_or_else(|| "application/octet-stream".to_owned())
    };
    let response_file_name = if record.is_encrypted {
        "encrypted.bin".to_owned()
    } else {
        record.file_name.clone()
    };
    let backend_kind = state.storage.backend_kind();

    let download_url = presign_main_download(&state, backend_kind, &record, &detected_mime)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let thumbnail_download_url = presign_thumbnail_download(&state, backend_kind, &record)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let actual_size = record
        .actual_size_bytes
        .unwrap_or(record.declared_size_bytes);
    Ok((
        StatusCode::OK,
        Json(DownloadUrlResponse {
            download_url,
            thumbnail_download_url,
            detected_mime,
            file_name: response_file_name,
            actual_size_bytes: u64::try_from(actual_size).unwrap_or(0),
            expires_at: record.expires_at,
            sha256_hex: record.sha256_hex,
            thumbnail_sha256_hex: record.thumbnail_sha256_hex,
            is_encrypted: record.is_encrypted,
        }),
    ))
}

pub(super) async fn authorize_media_download(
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

async fn presign_main_download(
    state: &MediaState,
    backend_kind: StorageBackendKind,
    record: &MediaObjectRecord,
    detected_mime: &str,
) -> Result<String, AppError> {
    let (file_name, content_type, allow_inline) = if record.is_encrypted {
        (
            "encrypted.bin".to_owned(),
            "application/octet-stream".to_owned(),
            false,
        )
    } else {
        (record.file_name.clone(), detected_mime.to_owned(), true)
    };
    presign_or_local_download(
        state,
        backend_kind,
        record.id,
        false,
        PresignedDownloadRequest {
            object_key: record.object_key.clone(),
            file_name,
            content_type,
            allow_inline,
            expires_in_secs: DEFAULT_PRESIGN_TTL_SECS,
        },
    )
    .await
}

async fn presign_thumbnail_download(
    state: &MediaState,
    backend_kind: StorageBackendKind,
    record: &MediaObjectRecord,
) -> Result<Option<String>, AppError> {
    let Some(ref thumb_key) = record.thumbnail_object_key else {
        return Ok(None);
    };
    let (file_name, content_type, allow_inline) = if record.is_encrypted {
        (
            "encrypted.bin".to_owned(),
            "application/octet-stream".to_owned(),
            false,
        )
    } else {
        (
            format!("thumb_{}", record.file_name),
            "image/jpeg".to_owned(),
            true,
        )
    };
    let url = presign_or_local_download(
        state,
        backend_kind,
        record.id,
        true,
        PresignedDownloadRequest {
            object_key: thumb_key.clone(),
            file_name,
            content_type,
            allow_inline,
            expires_in_secs: DEFAULT_PRESIGN_TTL_SECS,
        },
    )
    .await?;
    Ok(Some(url))
}

async fn presign_or_local_download(
    state: &MediaState,
    backend_kind: StorageBackendKind,
    media_id: Uuid,
    is_thumb: bool,
    req: PresignedDownloadRequest,
) -> Result<String, AppError> {
    let signed = state
        .storage_breaker
        .call(|| state.storage.presign_get(&req))
        .await?;
    if backend_kind == StorageBackendKind::LocalFs {
        Ok(build_local_stream_url(
            &state.public_base_url,
            media_id,
            false,
            is_thumb,
        ))
    } else {
        Ok(signed)
    }
}
