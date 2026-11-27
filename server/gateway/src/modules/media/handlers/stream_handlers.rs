//! `LocalFsStorage` bounded streaming upload (`PUT`) & `Range` download (`GET`) handlers (`ADR-003`).

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::header::CONTENT_LENGTH;
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use uuid::Uuid;

use chat_common::error::AppError;

use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};

use super::super::domain::{
    max_main_payload_bytes, max_thumbnail_payload_bytes, parse_content_sha256_header,
};
use super::super::types::{
    MAX_LOCAL_DISK_USAGE_PCT, MediaObjectRecord, MediaUsageScope, StreamPartQuery,
};
use super::MediaState;
use super::download_handlers::authorize_media_download;
use super::stream_io::{UploadStreamTarget, open_and_stream_local_file, stream_body_to_local_file};

static X_AMZ_CONTENT_SHA256: HeaderName = HeaderName::from_static("x-amz-content-sha256");

/// `PUT /api/v1/media/{media_id}/upload-stream` (`LocalFsStorage` fallback, `<= 64 KiB` chunks).
pub async fn upload_stream(
    State(state): State<MediaState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(media_id): Path<Uuid>,
    Query(query): Query<StreamPartQuery>,
    headers: HeaderMap,
    body: Body,
) -> Result<impl IntoResponse, HttpError> {
    let Some(ref local_fs) = state.local_fs else {
        return Err(HttpError::with_request_id(AppError::NotFound, req_id.0));
    };
    ensure_local_disk_capacity(&state)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let record = state
        .repo
        .get_media_object(media_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0.clone()))?;

    validate_upload_record_state(&record, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let (object_key, max_bytes, expected_record_sha256) =
        resolve_upload_part_target(&record, query.part.as_deref())
            .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    check_content_length_header(&headers, max_bytes)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let expected_header_sha256 = extract_content_sha256_header(&headers)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let target = UploadStreamTarget {
        object_key,
        max_bytes,
        expected_record_sha256,
        expected_header_sha256: expected_header_sha256.as_deref(),
    };
    stream_body_to_local_file(local_fs, &target, body)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok(StatusCode::OK)
}

/// `GET /api/v1/media/{media_id}/stream` (`LocalFsStorage` fallback with `nosniff` + `Range` + `<= 64 KiB`).
pub async fn download_stream(
    State(state): State<MediaState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Path(media_id): Path<Uuid>,
    Query(query): Query<StreamPartQuery>,
    headers: HeaderMap,
) -> Result<Response, HttpError> {
    let Some(ref local_fs) = state.local_fs else {
        return Err(HttpError::with_request_id(AppError::NotFound, req_id.0));
    };

    let record =
        authorize_media_download(&state, principal.user_id, media_id, state.clock.now_utc())
            .await
            .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let (object_key, mime, file_name, allow_inline) =
        resolve_download_part(&record, query.part.as_deref())
            .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    open_and_stream_local_file(
        local_fs,
        object_key,
        &headers,
        &mime,
        &file_name,
        allow_inline,
    )
    .await
    .map_err(|err| HttpError::with_request_id(err, req_id.0))
}

fn ensure_local_disk_capacity(state: &MediaState) -> Result<(), AppError> {
    if state.disk_probe.media_disk_usage_pct()? > MAX_LOCAL_DISK_USAGE_PCT {
        return Err(AppError::ExternalUnavailable {
            service: "local_disk",
        });
    }
    Ok(())
}

fn validate_upload_record_state(
    record: &MediaObjectRecord,
    caller_id: Uuid,
) -> Result<(), AppError> {
    if record.uploader_id != caller_id {
        return Err(AppError::Forbidden);
    }
    if record.status != "UPLOADING" {
        return Err(AppError::Conflict {
            message: "Media object is no longer accepting uploads".to_owned(),
        });
    }
    Ok(())
}

fn resolve_upload_part_target<'a>(
    record: &'a MediaObjectRecord,
    part: Option<&str>,
) -> Result<(&'a str, u64, Option<&'a str>), AppError> {
    if part == Some("thumbnail") {
        let thumb_key =
            record
                .thumbnail_object_key
                .as_deref()
                .ok_or_else(|| AppError::InvalidInput {
                    message: "Media object does not expect a thumbnail".to_owned(),
                })?;
        Ok((
            thumb_key,
            max_thumbnail_payload_bytes(record.is_encrypted),
            record.thumbnail_sha256_hex.as_deref(),
        ))
    } else {
        let scope = MediaUsageScope::from_db_str(&record.usage_scope)?;
        let max_cap = max_main_payload_bytes(scope, record.is_encrypted);
        let declared = u64::try_from(record.declared_size_bytes).unwrap_or(max_cap);
        Ok((
            record.object_key.as_str(),
            declared.min(max_cap),
            record.sha256_hex.as_deref(),
        ))
    }
}

fn resolve_download_part<'a>(
    record: &'a MediaObjectRecord,
    part: Option<&str>,
) -> Result<(&'a str, String, String, bool), AppError> {
    if part == Some("thumbnail") {
        let thumb_key = record
            .thumbnail_object_key
            .as_deref()
            .ok_or(AppError::NotFound)?;
        if record.is_encrypted {
            return Ok((
                thumb_key,
                "application/octet-stream".to_owned(),
                "encrypted.bin".to_owned(),
                false,
            ));
        }
        Ok((
            thumb_key,
            "image/jpeg".to_owned(),
            format!("thumb_{}", record.file_name),
            true,
        ))
    } else if record.is_encrypted {
        Ok((
            record.object_key.as_str(),
            "application/octet-stream".to_owned(),
            "encrypted.bin".to_owned(),
            false,
        ))
    } else {
        Ok((
            record.object_key.as_str(),
            record
                .detected_mime
                .clone()
                .unwrap_or_else(|| "application/octet-stream".to_owned()),
            record.file_name.clone(),
            true,
        ))
    }
}

fn check_content_length_header(headers: &HeaderMap, max_bytes: u64) -> Result<(), AppError> {
    if let Some(cl_val) = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        && cl_val > max_bytes
    {
        return Err(AppError::PayloadTooLarge {
            message: "Content-Length exceeds allowed upload size".to_owned(),
        });
    }
    Ok(())
}

fn extract_content_sha256_header(headers: &HeaderMap) -> Result<Option<String>, AppError> {
    let Some(val) = headers.get(&X_AMZ_CONTENT_SHA256) else {
        return Ok(None);
    };
    let raw = val.to_str().map_err(|_| AppError::InvalidInput {
        message: "x-amz-content-sha256 header must be valid ASCII".to_owned(),
    })?;
    parse_content_sha256_header(Some(raw))
}
