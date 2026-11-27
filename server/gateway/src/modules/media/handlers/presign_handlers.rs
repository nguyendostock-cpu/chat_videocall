//! `POST /api/v1/media/presign-upload` handler with atomic daily quota reservation (`HRK-G2-01`)
//! and `Idempotency-Key` deduplication (`MAJ-W52-04`).

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use chrono::{DateTime, Duration, Utc};
use tracing::warn;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::storage::{DEFAULT_PRESIGN_TTL_SECS, PresignedUploadRequest, StorageBackendKind};

use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::RateLimitBucket;

use super::super::domain::{build_local_stream_url, build_media_object_keys, headers_to_map};
use super::super::types::{
    MediaObjectRecord, MediaUsageScope, NewMediaObject, PresignUploadRequest,
    PresignUploadResponse, ValidatedPresignMeta,
};
use super::MediaState;

const IDEMPOTENCY_KEY_HEADER: &str = "idempotency-key";
const MAX_IDEMPOTENCY_KEY_LEN: usize = 128;
const INVALID_IDEMPOTENCY_KEY_MSG: &str =
    "Idempotency-Key must be 1..=128 printable ASCII characters";

struct PresignCtx<'a> {
    state: &'a MediaState,
    uploader_id: Uuid,
    body: &'a PresignUploadRequest,
    meta: &'a ValidatedPresignMeta,
    idempotency_key: Option<&'a str>,
    now: DateTime<Utc>,
    req_id: &'a RequestId,
}

impl PresignCtx<'_> {
    fn http_err(&self, err: AppError) -> HttpError {
        HttpError::with_request_id(err, self.req_id.0.clone())
    }
}

/// `POST /api/v1/media/presign-upload`
pub async fn presign_upload(
    State(state): State<MediaState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    headers: HeaderMap,
    Json(body): Json<PresignUploadRequest>,
) -> Result<impl IntoResponse, HttpError> {
    let map_err = |err| HttpError::with_request_id(err, req_id.0.clone());
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(map_err)?;

    let idempotency_key = parse_idempotency_key(&headers).map_err(map_err)?;
    let meta = ValidatedPresignMeta::parse(&body).map_err(map_err)?;
    check_presign_rbac(&state, principal.user_id, &body)
        .await
        .map_err(map_err)?;

    let ctx = PresignCtx {
        state: &state,
        uploader_id: principal.user_id,
        body: &body,
        meta: &meta,
        idempotency_key: idempotency_key.as_deref(),
        now: state.clock.now_utc(),
        req_id: &req_id,
    };

    if let Some(key) = ctx.idempotency_key
        && let Some(existing) = state
            .repo
            .find_by_idempotency_key(ctx.uploader_id, key)
            .await
            .map_err(|err| ctx.http_err(err))?
    {
        let resp = replay_existing_presign(&ctx, &existing)
            .await
            .map_err(|err| ctx.http_err(err))?;
        return Ok((StatusCode::OK, Json(resp)));
    }

    let reserved = state
        .repo
        .reserve_daily_quota(
            ctx.uploader_id,
            ctx.now.date_naive(),
            ctx.meta.total_reserved_bytes,
            ctx.now,
        )
        .await
        .map_err(|err| ctx.http_err(err))?;
    if reserved.is_none() {
        return Err(ctx.http_err(AppError::QuotaExceeded));
    }

    execute_presign_after_quota(&ctx).await
}

fn parse_idempotency_key(headers: &HeaderMap) -> Result<Option<String>, AppError> {
    let mut values = headers.get_all(IDEMPOTENCY_KEY_HEADER).iter();
    let Some(first) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(AppError::InvalidInput {
            message: "duplicate Idempotency-Key header is not allowed".to_owned(),
        });
    }
    let invalid = || AppError::InvalidInput {
        message: INVALID_IDEMPOTENCY_KEY_MSG.to_owned(),
    };
    let trimmed = first.to_str().map_err(|_| invalid())?.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_IDEMPOTENCY_KEY_LEN || !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(invalid());
    }
    Ok(Some(trimmed.to_owned()))
}

async fn check_presign_rbac(
    state: &MediaState,
    user_id: Uuid,
    body: &PresignUploadRequest,
) -> Result<(), AppError> {
    let Some(conv_id) = body.conversation_id else {
        return Ok(());
    };
    let role = state.repo.member_role(conv_id, user_id).await?;
    let allowed = match body.usage_scope {
        MediaUsageScope::Message => role.is_some(),
        MediaUsageScope::Avatar => matches!(role.as_deref(), Some("OWNER" | "ADMIN")),
    };
    allowed.then_some(()).ok_or(AppError::Forbidden)
}

async fn execute_presign_after_quota(
    ctx: &PresignCtx<'_>,
) -> Result<(StatusCode, Json<PresignUploadResponse>), HttpError> {
    let media_id = Uuid::now_v7();
    let (object_key, thumbnail_object_key) = match persist_uploading_media_object(ctx, media_id)
        .await
    {
        Ok(keys) => keys,
        Err(AppError::Conflict { .. }) if ctx.idempotency_key.is_some() => {
            return resolve_idempotency_insert_race(ctx, ctx.idempotency_key.unwrap_or_default())
                .await;
        }
        Err(err) => {
            // `gate-2-critique.md` §5 #2: refund quota ONLY on internal 5xx server/storage failures.
            if err.http_status().is_server_error() {
                refund_quota_best_effort(ctx, "5xx presign failure").await;
            }
            return Err(ctx.http_err(err));
        }
    };

    match build_presigned_upload_response(
        ctx,
        media_id,
        object_key,
        thumbnail_object_key.as_deref(),
    )
    .await
    {
        Ok(resp) => Ok((StatusCode::CREATED, Json(resp))),
        Err(err) => {
            if err.http_status().is_server_error() {
                refund_quota_best_effort(ctx, "5xx presign failure").await;
            }
            Err(ctx.http_err(err))
        }
    }
}

async fn resolve_idempotency_insert_race(
    ctx: &PresignCtx<'_>,
    idempotency_key: &str,
) -> Result<(StatusCode, Json<PresignUploadResponse>), HttpError> {
    refund_quota_best_effort(ctx, "idempotency race conflict").await;
    let existing = ctx
        .state
        .repo
        .find_by_idempotency_key(ctx.uploader_id, idempotency_key)
        .await
        .map_err(|err| ctx.http_err(err))?
        .ok_or_else(|| {
            let msg = "concurrent idempotency conflict".to_owned();
            ctx.http_err(AppError::Conflict { message: msg })
        })?;
    let resp = replay_existing_presign(ctx, &existing)
        .await
        .map_err(|err| ctx.http_err(err))?;
    Ok((StatusCode::OK, Json(resp)))
}

async fn replay_existing_presign(
    ctx: &PresignCtx<'_>,
    existing: &MediaObjectRecord,
) -> Result<PresignUploadResponse, AppError> {
    if matches!(existing.status.as_str(), "REVOKED" | "EXPIRED")
        || existing.expires_at.is_some_and(|exp| exp <= ctx.now)
    {
        return Err(AppError::MediaExpired);
    }
    if !matches_idempotency_fingerprint(existing, ctx.body, ctx.meta) {
        return Err(AppError::Conflict {
            message: "Idempotency-Key already bound to a different media upload".to_owned(),
        });
    }
    build_presigned_upload_response(
        ctx,
        existing.id,
        existing.object_key.clone(),
        existing.thumbnail_object_key.as_deref(),
    )
    .await
}

fn matches_idempotency_fingerprint(
    existing: &MediaObjectRecord,
    body: &PresignUploadRequest,
    meta: &ValidatedPresignMeta,
) -> bool {
    existing.usage_scope == body.usage_scope.as_db_str()
        && existing.conversation_id == body.conversation_id
        && i64::try_from(body.declared_size_bytes).ok() == Some(existing.declared_size_bytes)
        && existing.sha256_hex.as_deref().map(str::trim) == Some(meta.sha256_hex.as_str())
        && existing.thumbnail_sha256_hex.as_deref().map(str::trim)
            == meta.thumbnail_sha256_hex.as_deref()
        && existing.media_kind == body.media_kind.as_db_str()
        && existing.thumbnail_object_key.is_some() == body.has_thumbnail
        && existing.is_encrypted == body.is_encrypted
}

async fn build_presigned_upload_response(
    ctx: &PresignCtx<'_>,
    media_id: Uuid,
    object_key: String,
    thumbnail_object_key: Option<&str>,
) -> Result<PresignUploadResponse, AppError> {
    let backend_kind = ctx.state.storage.backend_kind();
    let main_req = PresignedUploadRequest {
        object_key,
        content_length: ctx.body.declared_size_bytes,
        sha256_hex: ctx.meta.sha256_hex.clone(),
        expires_in_secs: DEFAULT_PRESIGN_TTL_SECS,
    };
    let main_presigned = ctx
        .state
        .storage_breaker
        .call(|| ctx.state.storage.presign_put(&main_req))
        .await?;

    let (thumbnail_upload_url, thumbnail_required_headers) =
        presign_thumbnail_put(ctx, media_id, backend_kind, thumbnail_object_key).await?;

    let upload_url = if backend_kind == StorageBackendKind::LocalFs {
        build_local_stream_url(&ctx.state.public_base_url, media_id, true, false)
    } else {
        main_presigned.url
    };
    let ttl_secs = i64::try_from(main_presigned.expires_in_secs).unwrap_or(300);

    Ok(PresignUploadResponse {
        media_id,
        storage_backend: backend_kind.as_db_str().to_owned(),
        upload_method: "PUT".to_owned(),
        upload_url,
        required_headers: headers_to_map(main_presigned.required_headers),
        thumbnail_upload_url,
        thumbnail_required_headers,
        expires_at: ctx.now + Duration::seconds(ttl_secs),
    })
}

async fn persist_uploading_media_object(
    ctx: &PresignCtx<'_>,
    media_id: Uuid,
) -> Result<(String, Option<String>), AppError> {
    let owner_id = match ctx.body.usage_scope {
        MediaUsageScope::Message => ctx.uploader_id,
        MediaUsageScope::Avatar => ctx.body.conversation_id.unwrap_or(ctx.uploader_id),
    };
    let (object_key, thumbnail_object_key) = build_media_object_keys(
        ctx.body.usage_scope,
        owner_id,
        media_id,
        ctx.now.date_naive(),
        ctx.body.has_thumbnail,
    );
    let expires_at = (ctx.body.usage_scope == MediaUsageScope::Message).then(|| {
        ctx.now + Duration::days(i64::from(ctx.state.config_store.load().server_ttl_days))
    });

    ctx.state
        .repo
        .insert_media_object(&NewMediaObject {
            id: media_id,
            usage_scope: ctx.body.usage_scope,
            conversation_id: ctx.body.conversation_id,
            uploader_id: ctx.uploader_id,
            storage_backend: ctx.state.storage.backend_kind(),
            object_key: object_key.clone(),
            thumbnail_object_key: thumbnail_object_key.clone(),
            file_name: ctx.meta.file_name.clone(),
            declared_size_bytes: ctx.body.declared_size_bytes,
            sha256_hex: ctx.meta.sha256_hex.clone(),
            thumbnail_sha256_hex: ctx.meta.thumbnail_sha256_hex.clone(),
            media_kind: ctx.body.media_kind,
            width: ctx.body.width,
            height: ctx.body.height,
            expires_at,
            created_at: ctx.now,
            idempotency_key: ctx.idempotency_key.map(str::to_owned),
            is_encrypted: ctx.body.is_encrypted,
        })
        .await?;
    Ok((object_key, thumbnail_object_key))
}

async fn presign_thumbnail_put(
    ctx: &PresignCtx<'_>,
    media_id: Uuid,
    backend_kind: StorageBackendKind,
    thumbnail_object_key: Option<&str>,
) -> Result<(Option<String>, Option<BTreeMap<String, String>>), AppError> {
    let Some(thumb_key) = thumbnail_object_key else {
        return Ok((None, None));
    };
    let thumb_req = PresignedUploadRequest {
        object_key: thumb_key.to_owned(),
        content_length: ctx.body.thumbnail_size_bytes.unwrap_or(0),
        sha256_hex: ctx
            .meta
            .thumbnail_sha256_hex
            .clone()
            .unwrap_or_else(|| "UNSIGNED-PAYLOAD".to_owned()),
        expires_in_secs: DEFAULT_PRESIGN_TTL_SECS,
    };
    let thumb_presigned = ctx
        .state
        .storage_breaker
        .call(|| ctx.state.storage.presign_put(&thumb_req))
        .await?;
    let url = if backend_kind == StorageBackendKind::LocalFs {
        build_local_stream_url(&ctx.state.public_base_url, media_id, true, true)
    } else {
        thumb_presigned.url
    };
    Ok((
        Some(url),
        Some(headers_to_map(thumb_presigned.required_headers)),
    ))
}

async fn refund_quota_best_effort(ctx: &PresignCtx<'_>, reason: &str) {
    if let Err(refund_err) = ctx
        .state
        .repo
        .refund_daily_quota(
            ctx.uploader_id,
            ctx.now.date_naive(),
            ctx.meta.total_reserved_bytes,
            ctx.state.clock.now_utc(),
        )
        .await
    {
        warn!(
            service = "gateway",
            request_id = %ctx.req_id.0,
            error_code = refund_err.error_code().as_str(),
            reason,
            "failed to refund daily media quota"
        );
    }
}
