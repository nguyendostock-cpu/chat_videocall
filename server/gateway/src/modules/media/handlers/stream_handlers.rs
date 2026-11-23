//! `LocalFsStorage` bounded streaming upload (`PUT`) & `Range` download (`GET`) handlers (`ADR-003`).

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::header::{
    ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::{StreamExt as _, stream};
use tokio::fs;
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _, SeekFrom};
use uuid::Uuid;

use chat_common::config::MAX_ATTACHMENT_BYTES;
use chat_common::error::AppError;
use chat_common::storage::{LocalFsStorage, build_content_disposition};

use crate::middleware::auth_jwt::{AuthPrincipal, HttpError, RequestId};

use super::super::domain::parse_single_byte_range;
use super::super::types::{
    LOCAL_STREAM_CHUNK_BYTES, MAX_LOCAL_DISK_USAGE_PCT, MAX_THUMBNAIL_BYTES, MediaObjectRecord,
    StreamPartQuery,
};
use super::MediaState;
use super::download_handlers::authorize_media_download;

static X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");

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

    if record.uploader_id != principal.user_id {
        return Err(HttpError::with_request_id(AppError::Forbidden, req_id.0));
    }
    if record.status != "UPLOADING" {
        return Err(HttpError::with_request_id(
            AppError::Conflict {
                message: "Media object is no longer accepting uploads".to_owned(),
            },
            req_id.0,
        ));
    }

    let (target_key, max_bytes) = resolve_upload_part_target(&record, query.part.as_deref())
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    check_content_length_header(&headers, max_bytes)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    stream_body_to_local_file(local_fs, target_key, max_bytes, body)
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

    let (object_key, mime, file_name) = resolve_download_part(&record, query.part.as_deref())
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let path = local_fs
        .resolve_path(object_key)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let file = match fs::File::open(&path).await {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(HttpError::with_request_id(AppError::MediaExpired, req_id.0));
        }
        Err(err) => {
            return Err(HttpError::with_request_id(
                AppError::Storage(Box::new(err)),
                req_id.0,
            ));
        }
    };

    build_local_file_stream_response(file, &headers, &mime, &file_name)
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

fn resolve_upload_part_target<'a>(
    record: &'a MediaObjectRecord,
    part: Option<&str>,
) -> Result<(&'a str, u64), AppError> {
    if part == Some("thumbnail") {
        let thumb_key =
            record
                .thumbnail_object_key
                .as_deref()
                .ok_or_else(|| AppError::InvalidInput {
                    message: "Media object does not expect a thumbnail".to_owned(),
                })?;
        Ok((thumb_key, MAX_THUMBNAIL_BYTES))
    } else {
        let declared = u64::try_from(record.declared_size_bytes).unwrap_or(MAX_ATTACHMENT_BYTES);
        Ok((
            record.object_key.as_str(),
            declared.min(MAX_ATTACHMENT_BYTES),
        ))
    }
}

fn resolve_download_part<'a>(
    record: &'a MediaObjectRecord,
    part: Option<&str>,
) -> Result<(&'a str, String, String), AppError> {
    if part == Some("thumbnail") {
        let thumb_key = record
            .thumbnail_object_key
            .as_deref()
            .ok_or(AppError::NotFound)?;
        Ok((
            thumb_key,
            "image/jpeg".to_owned(),
            format!("thumb_{}", record.file_name),
        ))
    } else {
        Ok((
            record.object_key.as_str(),
            record
                .detected_mime
                .clone()
                .unwrap_or_else(|| "application/octet-stream".to_owned()),
            record.file_name.clone(),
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

async fn stream_body_to_local_file(
    local_fs: &LocalFsStorage,
    object_key: &str,
    max_bytes: u64,
    body: Body,
) -> Result<(), AppError> {
    let target_path = local_fs.resolve_path(object_key)?;
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
    }
    let tmp_path = target_path.with_extension(format!("part.{}", Uuid::now_v7()));
    let mut file = fs::File::create(&tmp_path)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    let mut written: u64 = 0;
    let mut data_stream = body.into_data_stream();
    while let Some(chunk_res) = data_stream.next().await {
        let chunk = match chunk_res {
            Ok(bytes) => bytes,
            Err(err) => {
                remove_temp_file_best_effort(&tmp_path).await;
                return Err(AppError::InvalidInput {
                    message: format!("upload stream interrupted: {err}"),
                });
            }
        };
        let chunk_len = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if written.saturating_add(chunk_len) > max_bytes {
            remove_temp_file_best_effort(&tmp_path).await;
            return Err(AppError::PayloadTooLarge {
                message: "Upload stream exceeded maximum size limit".to_owned(),
            });
        }
        for slice in chunk.chunks(LOCAL_STREAM_CHUNK_BYTES) {
            if let Err(err) = file.write_all(slice).await {
                remove_temp_file_best_effort(&tmp_path).await;
                return Err(AppError::Storage(Box::new(err)));
            }
        }
        written = written.saturating_add(chunk_len);
    }

    if let Err(err) = file.flush().await {
        remove_temp_file_best_effort(&tmp_path).await;
        return Err(AppError::Storage(Box::new(err)));
    }
    drop(file);

    fs::rename(&tmp_path, &target_path)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(())
}

async fn remove_temp_file_best_effort(path: &std::path::Path) {
    if let Err(err) = fs::remove_file(path).await {
        tracing::debug!(
            service = "gateway",
            error = %err,
            "failed to remove temporary upload staging file"
        );
    }
}

async fn build_local_file_stream_response(
    mut file: fs::File,
    headers: &HeaderMap,
    mime: &str,
    file_name: &str,
) -> Result<Response, AppError> {
    let total_len = file
        .metadata()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?
        .len();

    let (status, start, remaining, content_range) =
        match headers.get(RANGE).and_then(|v| v.to_str().ok()) {
            Some(raw_range) => {
                let Some((start, end)) = parse_single_byte_range(raw_range, total_len) else {
                    return Ok(range_not_satisfiable_response(total_len));
                };
                let len = end.saturating_sub(start).saturating_add(1);
                (
                    StatusCode::PARTIAL_CONTENT,
                    start,
                    len,
                    Some(format!("bytes {start}-{end}/{total_len}")),
                )
            }
            None => (StatusCode::OK, 0, total_len, None),
        };

    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
    }

    let body_stream = bounded_file_stream(file, remaining);
    let mut resp = Response::new(Body::from_stream(body_stream));
    *resp.status_mut() = status;
    populate_stream_headers(
        resp.headers_mut(),
        mime,
        file_name,
        remaining,
        content_range.as_deref(),
    );
    Ok(resp)
}

fn range_not_satisfiable_response(total_len: u64) -> Response {
    let mut resp = Response::new(Body::empty());
    *resp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
    if let Ok(val) = HeaderValue::from_str(&format!("bytes */{total_len}")) {
        resp.headers_mut().insert(CONTENT_RANGE, val);
    }
    resp.headers_mut().insert(
        X_CONTENT_TYPE_OPTIONS.clone(),
        HeaderValue::from_static("nosniff"),
    );
    resp
}

fn bounded_file_stream(
    file: fs::File,
    remaining: u64,
) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> {
    stream::unfold((file, remaining), |(mut f, rem)| async move {
        if rem == 0 {
            return None;
        }
        let to_read = usize::try_from(rem.min(LOCAL_STREAM_CHUNK_BYTES as u64))
            .unwrap_or(LOCAL_STREAM_CHUNK_BYTES);
        let mut buf = vec![0_u8; to_read];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                let next_rem = rem.saturating_sub(u64::try_from(n).unwrap_or(0));
                Some((Ok(Bytes::from(buf)), (f, next_rem)))
            }
            Err(err) => Some((Err(err), (f, 0))),
        }
    })
}

fn populate_stream_headers(
    hdrs: &mut HeaderMap,
    mime: &str,
    file_name: &str,
    remaining: u64,
    content_range: Option<&str>,
) {
    let disposition = build_content_disposition(file_name, mime, true);
    hdrs.insert(
        X_CONTENT_TYPE_OPTIONS.clone(),
        HeaderValue::from_static("nosniff"),
    );
    hdrs.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(ct) = HeaderValue::from_str(mime) {
        hdrs.insert(CONTENT_TYPE, ct);
    }
    if let Ok(cd) = HeaderValue::from_str(&disposition) {
        hdrs.insert(CONTENT_DISPOSITION, cd);
    }
    if let Ok(cl) = HeaderValue::from_str(&remaining.to_string()) {
        hdrs.insert(CONTENT_LENGTH, cl);
    }
    if let Some(cr) = content_range
        && let Ok(cr_val) = HeaderValue::from_str(cr)
    {
        hdrs.insert(CONTENT_RANGE, cr_val);
    }
}
