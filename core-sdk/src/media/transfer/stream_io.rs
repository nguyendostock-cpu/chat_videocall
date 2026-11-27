//! Disk-streaming HTTP/2 PUT/GET I/O (`<= 64 KiB` chunks), streaming `Sha256` digest verification,
//! throttled progress reporting (`>= 128 KiB` or `>= 100 ms`), and `watch`-based transfer
//! cancellation (`ATT-04`, `ATT-08`, `ATT-11`, Wave 5.2 `M2`).

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::StreamExt as _;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};
use sha2::{Digest as _, Sha256};
use tokio::fs::File;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::watch;

use crate::transport::{CoreErrorCode, MediaTransferState, TransportError};

use super::origin_auth::maybe_gateway_bearer_header;
use super::{MediaTransferService, STREAM_CHUNK_BYTES};

pub(super) const PROGRESS_MIN_DELTA_BYTES: u64 = 128 * 1024;
pub(super) const PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(100);

/// Thread-safe cancellation registry backed purely by `tokio::sync::watch` (`0` extra crates).
#[derive(Debug, Default, Clone)]
pub(super) struct TransferCancelRegistry {
    tokens: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
}

impl TransferCancelRegistry {
    pub(super) fn register(&self, id: &str) -> (watch::Receiver<bool>, TransferCancelGuard) {
        let (tx, rx) = watch::channel(false);
        if let Ok(mut guard) = self.tokens.lock() {
            guard.insert(id.to_owned(), tx);
        }
        (
            rx,
            TransferCancelGuard {
                registry: self.clone(),
                transfer_id: id.to_owned(),
            },
        )
    }

    pub(super) fn cancel(&self, id: &str) -> bool {
        let Ok(guard) = self.tokens.lock() else {
            return false;
        };
        guard.get(id).is_some_and(|tx| {
            let _ = tx.send(true);
            true
        })
    }

    fn unregister(&self, id: &str) {
        if let Ok(mut guard) = self.tokens.lock() {
            guard.remove(id);
        }
    }
}

pub(super) struct TransferCancelGuard {
    registry: TransferCancelRegistry,
    transfer_id: String,
}

impl Drop for TransferCancelGuard {
    fn drop(&mut self) {
        self.registry.unregister(&self.transfer_id);
    }
}

struct ProgressThrottle {
    last_bytes: u64,
    last_emit: Instant,
}

impl ProgressThrottle {
    fn new() -> Self {
        Self {
            last_bytes: 0,
            last_emit: Instant::now(),
        }
    }

    fn should_emit(&mut self, transferred: u64, total: u64) -> bool {
        let now = Instant::now();
        let hit = (total > 0 && transferred >= total)
            || transferred.saturating_sub(self.last_bytes) >= PROGRESS_MIN_DELTA_BYTES
            || now.duration_since(self.last_emit) >= PROGRESS_MIN_INTERVAL;
        if hit {
            self.last_bytes = transferred;
            self.last_emit = now;
        }
        hit
    }
}

struct PutStreamState {
    file: File,
    cancel_rx: watch::Receiver<bool>,
    svc: MediaTransferService,
    media_id: String,
    transferred: u64,
    total_bytes: u64,
    throttle: ProgressThrottle,
}

pub(super) async fn stream_put_file(
    svc: &MediaTransferService,
    media_id: &str,
    upload_url: &str,
    required_headers: &HashMap<String, String>,
    file_path: &Path,
    total_bytes: u64,
    cancel_rx: watch::Receiver<bool>,
) -> Result<(), TransportError> {
    let mut headers = build_presigned_headers(required_headers)?;
    if !headers.contains_key(AUTHORIZATION)
        && let Some(bearer) = maybe_gateway_bearer_header(&svc.http, upload_url).await?
    {
        headers.insert(AUTHORIZATION, bearer);
    }
    let file = File::open(file_path)
        .await
        .map_err(|e| err_code(CoreErrorCode::InvalidInput, format!("open PUT: {e}")))?;

    svc.emit_progress(
        media_id,
        0,
        total_bytes,
        MediaTransferState::InProgress,
        None,
    );
    let state = PutStreamState {
        file,
        cancel_rx: cancel_rx.clone(),
        svc: svc.clone(),
        media_id: media_id.to_owned(),
        transferred: 0,
        total_bytes,
        throttle: ProgressThrottle::new(),
    };
    let stream = futures_util::stream::try_unfold(state, read_next_put_chunk);
    let resp = svc
        .stream_client
        .put(upload_url)
        .headers(headers)
        .header(reqwest::header::CONTENT_LENGTH, total_bytes)
        .body(reqwest::Body::wrap_stream(stream))
        .send()
        .await
        .map_err(|e| map_put_transport_error(&e, *cancel_rx.borrow()))?;

    if !resp.status().is_success() {
        return Err(err_code(
            CoreErrorCode::from_http_status(resp.status().as_u16()),
            format!("presigned upload HTTP {}", resp.status().as_u16()),
        ));
    }
    svc.emit_progress(
        media_id,
        total_bytes,
        total_bytes,
        MediaTransferState::InProgress,
        None,
    );
    Ok(())
}

async fn read_next_put_chunk(
    mut st: PutStreamState,
) -> Result<Option<(Bytes, PutStreamState)>, std::io::Error> {
    if *st.cancel_rx.borrow() {
        return Err(std::io::Error::new(
            ErrorKind::Interrupted,
            "media upload cancelled",
        ));
    }
    let mut buf = vec![0_u8; STREAM_CHUNK_BYTES];
    let n = st.file.read(&mut buf).await?;
    if n == 0 {
        return Ok(None);
    }
    buf.truncate(n);
    st.transferred = st.transferred.saturating_add(u64::try_from(n).unwrap_or(0));
    if st.throttle.should_emit(st.transferred, st.total_bytes) {
        st.svc.emit_progress(
            &st.media_id,
            st.transferred,
            st.total_bytes,
            MediaTransferState::InProgress,
            None,
        );
    }
    Ok(Some((Bytes::from(buf), st)))
}

/// Streams HTTP GET body directly to `dest_part_path` in `<= 64 KiB` chunks while computing
/// incremental `Sha256`, returning `(bytes_written, lowercase_sha256_hex)`.
pub(super) async fn stream_get_to_disk(
    svc: &MediaTransferService,
    media_id: &str,
    download_url: &str,
    dest_part_path: &Path,
    expected_total: u64,
    max_bytes: u64,
    cancel_rx: watch::Receiver<bool>,
) -> Result<(u64, String), TransportError> {
    if *cancel_rx.borrow() {
        return Err(cancelled_error("download"));
    }
    let resp = send_download_request(svc, download_url).await?;
    let mut out_file = File::create(dest_part_path)
        .await
        .map_err(|e| err_code(CoreErrorCode::Internal, format!("create part: {e}")))?;
    let mut stream = resp.bytes_stream();
    let (mut written, mut hasher, mut throttle) = (0_u64, Sha256::new(), ProgressThrottle::new());

    while let Some(chunk_res) = stream.next().await {
        if *cancel_rx.borrow() {
            return Err(cancelled_error("download"));
        }
        let chunk = chunk_res.map_err(|e| {
            err_code(
                CoreErrorCode::ServiceUnavailable,
                format!("stream read: {e}"),
            )
        })?;
        written = write_bounded_chunk(
            &mut out_file,
            &mut hasher,
            &chunk,
            written,
            max_bytes,
            &cancel_rx,
        )
        .await?;
        let total = expected_total.max(written);
        if throttle.should_emit(written, total) {
            svc.emit_progress(
                media_id,
                written,
                total,
                MediaTransferState::InProgress,
                None,
            );
        }
    }
    out_file
        .flush()
        .await
        .map_err(|e| err_code(CoreErrorCode::Internal, format!("flush: {e}")))?;
    Ok((written, hex::encode(hasher.finalize())))
}

async fn send_download_request(
    svc: &MediaTransferService,
    download_url: &str,
) -> Result<reqwest::Response, TransportError> {
    let mut req = svc.stream_client.get(download_url);
    if let Some(bearer) = maybe_gateway_bearer_header(&svc.http, download_url).await? {
        req = req.header(AUTHORIZATION, bearer);
    }
    let resp = req.send().await.map_err(|e| {
        let code = if e.is_timeout() || e.is_connect() {
            CoreErrorCode::ServiceUnavailable
        } else {
            CoreErrorCode::Internal
        };
        err_code(code, format!("streaming media GET failed: {e}"))
    })?;
    if resp.status() == reqwest::StatusCode::GONE {
        return Err(err_code(
            CoreErrorCode::MediaExpired,
            "media expired during download",
        ));
    }
    if !resp.status().is_success() {
        return Err(err_code(
            CoreErrorCode::from_http_status(resp.status().as_u16()),
            format!("media download HTTP {}", resp.status().as_u16()),
        ));
    }
    Ok(resp)
}

async fn write_bounded_chunk(
    out_file: &mut File,
    hasher: &mut Sha256,
    chunk: &[u8],
    mut written: u64,
    max_bytes: u64,
    cancel_rx: &watch::Receiver<bool>,
) -> Result<u64, TransportError> {
    for slice in chunk.chunks(STREAM_CHUNK_BYTES) {
        if *cancel_rx.borrow() {
            return Err(cancelled_error("download"));
        }
        let next = written.saturating_add(u64::try_from(slice.len()).unwrap_or(0));
        if next > max_bytes {
            return Err(err_code(
                CoreErrorCode::PayloadTooLarge,
                format!("exceeded {max_bytes} B"),
            ));
        }
        hasher.update(slice);
        out_file
            .write_all(slice)
            .await
            .map_err(|e| err_code(CoreErrorCode::Internal, format!("write: {e}")))?;
        written = next;
    }
    Ok(written)
}

pub(super) async fn stream_copy_to_part(src: &Path, dst_part: &Path) -> Result<(), TransportError> {
    let mut reader = File::open(src)
        .await
        .map_err(|e| err_code(CoreErrorCode::InvalidInput, format!("open src: {e}")))?;
    let mut writer = File::create(dst_part)
        .await
        .map_err(|e| err_code(CoreErrorCode::Internal, format!("create part: {e}")))?;
    let mut buf = vec![0_u8; STREAM_CHUNK_BYTES];
    loop {
        let n = reader
            .read(&mut buf)
            .await
            .map_err(|e| err_code(CoreErrorCode::Internal, format!("read: {e}")))?;
        if n == 0 {
            break;
        }
        if let Some(chunk) = buf.get(..n) {
            writer
                .write_all(chunk)
                .await
                .map_err(|e| err_code(CoreErrorCode::Internal, format!("write: {e}")))?;
        }
    }
    writer
        .flush()
        .await
        .map_err(|e| err_code(CoreErrorCode::Internal, format!("flush: {e}")))
}

pub(super) fn sanitize_cache_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "blob.bin".to_owned()
    } else {
        cleaned
    }
}

fn build_presigned_headers(
    required: &HashMap<String, String>,
) -> Result<HeaderMap, TransportError> {
    let mut headers = HeaderMap::new();
    for (k, v) in required {
        let name = HeaderName::from_bytes(k.as_bytes())
            .map_err(|e| err_code(CoreErrorCode::InvalidInput, format!("bad header {k}: {e}")))?;
        let val = HeaderValue::from_str(v)
            .map_err(|e| err_code(CoreErrorCode::InvalidInput, format!("bad header val: {e}")))?;
        headers.insert(name, val);
    }
    Ok(headers)
}

fn map_put_transport_error(err: &reqwest::Error, cancelled: bool) -> TransportError {
    if cancelled {
        return cancelled_error("upload");
    }
    let code = if err.is_timeout() || err.is_connect() {
        CoreErrorCode::ServiceUnavailable
    } else {
        CoreErrorCode::Internal
    };
    err_code(code, format!("streaming media PUT failed: {err}"))
}

fn cancelled_error(dir: &str) -> TransportError {
    err_code(CoreErrorCode::Conflict, format!("media {dir} cancelled"))
}

fn err_code(code: CoreErrorCode, msg: impl Into<String>) -> TransportError {
    TransportError::new(code, msg)
}
