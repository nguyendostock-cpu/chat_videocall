//! Local filesystem bounded streaming I/O (`<= 64 KiB`) and SHA-256 verification (`ADR-003`).

use std::path::Path;

use axum::body::Body;
use axum::http::header::{
    ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use futures_util::{StreamExt as _, stream};
use sha2::{Digest as _, Sha256};
use tokio::fs;
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _, SeekFrom};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::storage::{LocalFsStorage, build_content_disposition};

use super::super::domain::{parse_single_byte_range, verify_upload_sha256};
use super::super::types::LOCAL_STREAM_CHUNK_BYTES;

static X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");

/// Target descriptor for bounded streaming writes into [`LocalFsStorage`].
pub(super) struct UploadStreamTarget<'a> {
    pub(super) object_key: &'a str,
    pub(super) max_bytes: u64,
    pub(super) expected_record_sha256: Option<&'a str>,
    pub(super) expected_header_sha256: Option<&'a str>,
}

/// Streams request body into a staging file (`<= 64 KiB` chunks), verifies SHA-256, then renames.
pub(super) async fn stream_body_to_local_file(
    local_fs: &LocalFsStorage,
    target: &UploadStreamTarget<'_>,
    body: Body,
) -> Result<(), AppError> {
    let target_path = local_fs.resolve_path(target.object_key)?;
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
    }
    let tmp_path = target_path.with_extension(format!("part.{}", Uuid::now_v7()));

    let actual_sha256 = match write_and_hash_stream(&tmp_path, target.max_bytes, body).await {
        Ok(digest) => digest,
        Err(err) => {
            remove_temp_file_best_effort(&tmp_path).await;
            return Err(err);
        }
    };

    if let Err(err) = verify_upload_sha256(
        &actual_sha256,
        target.expected_record_sha256,
        target.expected_header_sha256,
    ) {
        remove_temp_file_best_effort(&tmp_path).await;
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, &target_path).await {
        remove_temp_file_best_effort(&tmp_path).await;
        return Err(AppError::Storage(Box::new(err)));
    }
    Ok(())
}

/// Opens a local file from [`LocalFsStorage`] and builds a `Range`-capable bounded response.
pub(super) async fn open_and_stream_local_file(
    local_fs: &LocalFsStorage,
    object_key: &str,
    headers: &HeaderMap,
    mime: &str,
    file_name: &str,
    allow_inline: bool,
) -> Result<Response, AppError> {
    let path = local_fs.resolve_path(object_key)?;
    let file = match fs::File::open(&path).await {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::MediaExpired);
        }
        Err(err) => return Err(AppError::Storage(Box::new(err))),
    };
    build_local_file_stream_response(file, headers, mime, file_name, allow_inline).await
}

async fn write_and_hash_stream(
    tmp_path: &Path,
    max_bytes: u64,
    body: Body,
) -> Result<String, AppError> {
    let mut file = fs::File::create(tmp_path)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    let mut data_stream = body.into_data_stream();

    while let Some(chunk_res) = data_stream.next().await {
        let chunk = chunk_res.map_err(|err| AppError::InvalidInput {
            message: format!("upload stream interrupted: {err}"),
        })?;
        let chunk_len = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if written.saturating_add(chunk_len) > max_bytes {
            return Err(AppError::PayloadTooLarge {
                message: "Upload stream exceeded maximum size limit".to_owned(),
            });
        }
        for slice in chunk.chunks(LOCAL_STREAM_CHUNK_BYTES) {
            hasher.update(slice);
            file.write_all(slice)
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
        }
        written = written.saturating_add(chunk_len);
    }

    file.flush()
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    Ok(hex::encode(hasher.finalize()))
}

async fn remove_temp_file_best_effort(path: &Path) {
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
    allow_inline: bool,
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
        allow_inline,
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
    allow_inline: bool,
    remaining: u64,
    content_range: Option<&str>,
) {
    let disposition = build_content_disposition(file_name, mime, allow_inline);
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
