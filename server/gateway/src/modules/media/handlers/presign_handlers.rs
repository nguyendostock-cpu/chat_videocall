//! `POST /api/v1/media/presign-upload` handler with atomic daily quota reservation (`HRK-G2-01`).

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use tracing::warn;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::storage::{DEFAULT_PRESIGN_TTL_SECS, PresignedUploadRequest, StorageBackendKind};

use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::RateLimitBucket;

use super::super::domain::{build_local_stream_url, build_media_object_keys, headers_to_map};
use super::super::types::{
    MediaUsageScope, NewMediaObject, PresignUploadRequest, PresignUploadResponse,
    ValidatedPresignMeta,
};
use super::MediaState;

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

    let meta = ValidatedPresignMeta::parse(&body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    check_presign_rbac(
        &state,
        principal.user_id,
        body.usage_scope,
        body.conversation_id,
    )
    .await
    .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let now = state.clock.now_utc();
    let quota_date = now.date_naive();

    let reserved = state
        .repo
        .reserve_daily_quota(
            principal.user_id,
            quota_date,
            meta.total_reserved_bytes,
            now,
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    if reserved.is_none() {
        return Err(HttpError::with_request_id(
            AppError::QuotaExceeded,
            req_id.0,
        ));
    }

    match execute_presign_after_quota(&state, principal.user_id, &body, &meta, now).await {
        Ok(resp) => Ok((StatusCode::CREATED, Json(resp))),
        Err(err) => {
            maybe_refund_quota_on_5xx(
                &state,
                principal.user_id,
                quota_date,
                meta.total_reserved_bytes,
                &err,
                &req_id,
            )
            .await;
            Err(HttpError::with_request_id(err, req_id.0))
        }
    }
}

async fn check_presign_rbac(
    state: &MediaState,
    user_id: Uuid,
    usage_scope: MediaUsageScope,
    conversation_id: Option<Uuid>,
) -> Result<(), AppError> {
    let Some(conv_id) = conversation_id else {
        return Ok(());
    };
    let role = state.repo.member_role(conv_id, user_id).await?;
    let allowed = match usage_scope {
        MediaUsageScope::Message => role.is_some(),
        MediaUsageScope::Avatar => matches!(role.as_deref(), Some("OWNER" | "ADMIN")),
    };
    if !allowed {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

async fn execute_presign_after_quota(
    state: &MediaState,
    uploader_id: Uuid,
    body: &PresignUploadRequest,
    meta: &ValidatedPresignMeta,
    now: DateTime<Utc>,
) -> Result<PresignUploadResponse, AppError> {
    let media_id = Uuid::now_v7();
    let backend_kind = state.storage.backend_kind();
    let (object_key, thumbnail_object_key) =
        persist_uploading_media_object(state, media_id, uploader_id, backend_kind, body, meta, now)
            .await?;

    let main_req = PresignedUploadRequest {
        object_key,
        content_length: body.declared_size_bytes,
        sha256_hex: meta.sha256_hex.clone(),
        expires_in_secs: DEFAULT_PRESIGN_TTL_SECS,
    };
    let main_presigned = state
        .storage_breaker
        .call(|| state.storage.presign_put(&main_req))
        .await?;

    let (thumbnail_upload_url, thumbnail_required_headers) = presign_thumbnail_put(
        state,
        media_id,
        backend_kind,
        body,
        meta,
        thumbnail_object_key.as_deref(),
    )
    .await?;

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

async fn persist_uploading_media_object(
    state: &MediaState,
    media_id: Uuid,
    uploader_id: Uuid,
    backend_kind: StorageBackendKind,
    body: &PresignUploadRequest,
    meta: &ValidatedPresignMeta,
    now: DateTime<Utc>,
) -> Result<(String, Option<String>), AppError> {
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

    state
        .repo
        .insert_media_object(&NewMediaObject {
            id: media_id,
            usage_scope: body.usage_scope,
            conversation_id: body.conversation_id,
            uploader_id,
            storage_backend: backend_kind,
            object_key: object_key.clone(),
            thumbnail_object_key: thumbnail_object_key.clone(),
            file_name: meta.file_name.clone(),
            declared_size_bytes: body.declared_size_bytes,
            sha256_hex: meta.sha256_hex.clone(),
            thumbnail_sha256_hex: meta.thumbnail_sha256_hex.clone(),
            media_kind: body.media_kind,
            width: body.width,
            height: body.height,
            expires_at,
            created_at: now,
        })
        .await?;
    Ok((object_key, thumbnail_object_key))
}

async fn presign_thumbnail_put(
    state: &MediaState,
    media_id: Uuid,
    backend_kind: StorageBackendKind,
    body: &PresignUploadRequest,
    meta: &ValidatedPresignMeta,
    thumbnail_object_key: Option<&str>,
) -> Result<(Option<String>, Option<BTreeMap<String, String>>), AppError> {
    let Some(thumb_key) = thumbnail_object_key else {
        return Ok((None, None));
    };
    let thumb_sha = meta
        .thumbnail_sha256_hex
        .clone()
        .unwrap_or_else(|| "UNSIGNED-PAYLOAD".to_owned());
    let thumb_req = PresignedUploadRequest {
        object_key: thumb_key.to_owned(),
        content_length: body.thumbnail_size_bytes.unwrap_or(0),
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
    Ok((
        Some(url),
        Some(headers_to_map(thumb_presigned.required_headers)),
    ))
}

async fn maybe_refund_quota_on_5xx(
    state: &MediaState,
    user_id: Uuid,
    quota_date: NaiveDate,
    bytes: u64,
    err: &AppError,
    req_id: &RequestId,
) {
    // `gate-2-critique.md` §5 #2: refund quota ONLY on internal 5xx server/storage failures.
    if !err.http_status().is_server_error() {
        return;
    }
    if let Err(refund_err) = state
        .repo
        .refund_daily_quota(user_id, quota_date, bytes, state.clock.now_utc())
        .await
    {
        warn!(
            service = "gateway",
            request_id = %req_id.0,
            error_code = refund_err.error_code().as_str(),
            "failed to refund daily media quota after 5xx presign failure"
        );
    }
}
