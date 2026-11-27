//! `POST /api/v1/media/{media_id}/complete` handler with Magic Bytes verification (`HRK-G2-01`).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::error::AppError;

use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::RateLimitBucket;

use super::super::domain::{
    max_main_payload_bytes, max_thumbnail_payload_bytes, validate_main_magic_bytes,
    validate_thumbnail_magic_bytes,
};
use super::super::types::{
    CompleteUploadResponse, MAGIC_BYTES_RANGE_END, MediaKindDto, MediaObjectRecord, MediaUsageScope,
};
use super::MediaState;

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

    if record.status == "READY" {
        return Ok((StatusCode::OK, Json(ready_response_from_record(&record))));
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

fn ready_response_from_record(record: &MediaObjectRecord) -> CompleteUploadResponse {
    CompleteUploadResponse {
        media_id: record.id,
        status: "READY".to_owned(),
        detected_mime: if record.is_encrypted {
            "application/octet-stream".to_owned()
        } else {
            record
                .detected_mime
                .clone()
                .unwrap_or_else(|| "application/octet-stream".to_owned())
        },
        actual_size_bytes: record
            .actual_size_bytes
            .and_then(|v| u64::try_from(v).ok())
            .unwrap_or(0),
        expires_at: record.expires_at,
    }
}

async fn verify_uploaded_objects(
    state: &MediaState,
    record: &MediaObjectRecord,
    now: DateTime<Utc>,
) -> Result<(String, u64), AppError> {
    let (detected_mime, actual_len) = verify_main_object(state, record, now).await?;
    if let Some(ref thumb_key) = record.thumbnail_object_key {
        verify_thumbnail_object(state, record, thumb_key, now).await?;
    }
    Ok((detected_mime, actual_len))
}

async fn verify_main_object(
    state: &MediaState,
    record: &MediaObjectRecord,
    now: DateTime<Utc>,
) -> Result<(String, u64), AppError> {
    let scope = MediaUsageScope::from_db_str(&record.usage_scope)?;
    let kind = MediaKindDto::from_db_str(&record.media_kind)?;
    if record.is_encrypted && scope != MediaUsageScope::Message {
        return Err(reject_and_delete_media_pair(
            state,
            record,
            now,
            "Encrypted media is only permitted for MESSAGE scope",
        )
        .await);
    }
    let declared_u64 = u64::try_from(record.declared_size_bytes).unwrap_or(0);
    let max_allowed = max_main_payload_bytes(scope, record.is_encrypted);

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
    if record.is_encrypted {
        return Ok((
            "application/octet-stream".to_owned(),
            head_info.content_length,
        ));
    }

    let detected_mime = verify_main_magic_header(state, record, kind, scope, now).await?;
    Ok((detected_mime, head_info.content_length))
}

async fn verify_main_magic_header(
    state: &MediaState,
    record: &MediaObjectRecord,
    kind: MediaKindDto,
    scope: MediaUsageScope,
    now: DateTime<Utc>,
) -> Result<String, AppError> {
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
    Ok(detected_mime)
}

async fn verify_thumbnail_object(
    state: &MediaState,
    record: &MediaObjectRecord,
    thumb_key: &str,
    now: DateTime<Utc>,
) -> Result<(), AppError> {
    let max_thumb = max_thumbnail_payload_bytes(record.is_encrypted);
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
    if t_info.content_length == 0 || t_info.content_length > max_thumb {
        return Err(reject_and_delete_media_pair(
            state,
            record,
            now,
            &format!("Uploaded thumbnail exceeds {max_thumb} bytes or is empty"),
        )
        .await);
    }
    if record.is_encrypted {
        return Ok(());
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
    Ok(())
}

async fn reject_and_delete_media_pair(
    state: &MediaState,
    record: &MediaObjectRecord,
    now: DateTime<Utc>,
    reason: &str,
) -> AppError {
    delete_media_keys_best_effort(state, record).await;
    mark_revoked_best_effort(state, record.id, now).await;
    // Intentionally keep daily quota reserved (`gate-2-critique.md` §5 #2).
    AppError::InvalidInput {
        message: reason.to_owned(),
    }
}

async fn delete_media_keys_best_effort(state: &MediaState, record: &MediaObjectRecord) {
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
}

async fn mark_revoked_best_effort(state: &MediaState, media_id: Uuid, now: DateTime<Utc>) {
    if let Err(db_err) = state.repo.mark_revoked(media_id, now).await {
        warn!(
            service = "gateway",
            media_id = %media_id,
            error_code = db_err.error_code().as_str(),
            "failed to mark invalid media object REVOKED"
        );
    }
}
