//! Disk-streaming HTTP/2 PUT/GET I/O (`<= 64 KiB` chunks), throttled progress reporting
//! (`>= 128 KiB` or `>= 100 ms`), `watch`-based transfer cancellation, and sandbox file staging
//! (`ATT-04`, `ATT-06`, `ATT-08`, `BLK-W51-03`).

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::StreamExt as _;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};
use tokio::fs::File;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::watch;

use crate::transport::{CoreErrorCode, MediaTransferState, TransportError};

use super::origin_auth::maybe_gateway_bearer_header;
use super::{MediaTransferService, STREAM_CHUNK_BYTES};

/// Minimum byte delta between consecutive `InProgress` progress events (`128 KiB`).
pub(super) const PROGRESS_MIN_DELTA_BYTES: u64 = 128 * 1024;
/// Minimum wall-clock interval between consecutive `InProgress` progress events (`100 ms`).
pub(super) const PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(100);

/// Thread-safe cancellation registry backed purely by `tokio::sync::watch` (`0` extra crates).
#[derive(Debug, Default, Clone)]
pub(super) struct TransferCancelRegistry {
    tokens: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
}

impl TransferCancelRegistry {
    pub(super) fn register(
        &self,
        transfer_id: &str,
    ) -> (watch::Receiver<bool>, TransferCancelGuard) {
        let (tx, rx) = watch::channel(false);
        if let Ok(mut guard) = self.tokens.lock() {
            guard.insert(transfer_id.to_owned(), tx);
        }
        (
            rx,
            TransferCancelGuard {
                registry: self.clone(),
                transfer_id: transfer_id.to_owned(),
            },
        )
    }

    pub(super) fn cancel(&self, transfer_id: &str) -> bool {
        let Ok(guard) = self.tokens.lock() else {
            return false;
        };
        if let Some(tx) = guard.get(transfer_id) {
            let _ = tx.send(true);
            true
        } else {
            false
        }
    }

    fn unregister(&self, transfer_id: &str) {
        if let Ok(mut guard) = self.tokens.lock() {
            guard.remove(transfer_id);
        }
    }
}

/// RAII guard removing a transfer entry from [`TransferCancelRegistry`] on completion/abort.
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
        let reached_end = total > 0 && transferred >= total;
        let enough_bytes = transferred.saturating_sub(self.last_bytes) >= PROGRESS_MIN_DELTA_BYTES;
        let enough_time = now.duration_since(self.last_emit) >= PROGRESS_MIN_INTERVAL;
        if reached_end || enough_bytes || enough_time {
            self.last_bytes = transferred;
            self.last_emit = now;
            true
        } else {
            false
        }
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

    let file = File::open(file_path).await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("cannot open file for streaming PUT: {err}"),
        )
    })?;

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
        .map_err(|err| map_put_transport_error(&err, *cancel_rx.borrow()))?;

    if !resp.status().is_success() {
        return Err(TransportError::new(
            CoreErrorCode::from_http_status(resp.status().as_u16()),
            format!(
                "presigned upload rejected with HTTP {}",
                resp.status().as_u16()
            ),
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

pub(super) async fn stream_get_to_disk(
    svc: &MediaTransferService,
    media_id: &str,
    download_url: &str,
    dest_part_path: &Path,
    expected_total: u64,
    max_bytes: u64,
    cancel_rx: watch::Receiver<bool>,
) -> Result<u64, TransportError> {
    if *cancel_rx.borrow() {
        return Err(cancelled_error("download"));
    }
    let resp = send_download_request(svc, download_url).await?;
    let mut out_file = File::create(dest_part_path).await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::Internal,
            format!("failed to create download temp file: {err}"),
        )
    })?;

    let mut stream = resp.bytes_stream();
    let mut written = 0_u64;
    let mut throttle = ProgressThrottle::new();

    while let Some(chunk_res) = stream.next().await {
        if *cancel_rx.borrow() {
            return Err(cancelled_error("download"));
        }
        let chunk = chunk_res.map_err(|err| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                format!("media stream read error: {err}"),
            )
        })?;
        written =
            write_bounded_chunk(&mut out_file, &chunk, written, max_bytes, &cancel_rx).await?;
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

    out_file.flush().await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::Internal,
            format!("failed to flush downloaded media file: {err}"),
        )
    })?;
    Ok(written)
}

async fn send_download_request(
    svc: &MediaTransferService,
    download_url: &str,
) -> Result<reqwest::Response, TransportError> {
    let mut req = svc.stream_client.get(download_url);
    if let Some(bearer) = maybe_gateway_bearer_header(&svc.http, download_url).await? {
        req = req.header(AUTHORIZATION, bearer);
    }
    let resp = req.send().await.map_err(|err| {
        let code = if err.is_timeout() || err.is_connect() {
            CoreErrorCode::ServiceUnavailable
        } else {
            CoreErrorCode::Internal
        };
        TransportError::new(code, format!("streaming media GET failed: {err}"))
    })?;

    if resp.status() == reqwest::StatusCode::GONE {
        return Err(TransportError::new(
            CoreErrorCode::MediaExpired,
            "media expired during download",
        ));
    }
    if !resp.status().is_success() {
        return Err(TransportError::new(
            CoreErrorCode::from_http_status(resp.status().as_u16()),
            format!("media download failed with HTTP {}", resp.status().as_u16()),
        ));
    }
    Ok(resp)
}

async fn write_bounded_chunk(
    out_file: &mut File,
    chunk: &[u8],
    mut written: u64,
    max_bytes: u64,
    cancel_rx: &watch::Receiver<bool>,
) -> Result<u64, TransportError> {
    for slice in chunk.chunks(STREAM_CHUNK_BYTES) {
        if *cancel_rx.borrow() {
            return Err(cancelled_error("download"));
        }
        let next_written = written.saturating_add(u64::try_from(slice.len()).unwrap_or(0));
        if next_written > max_bytes {
            return Err(TransportError::new(
                CoreErrorCode::PayloadTooLarge,
                format!("downloaded media exceeded {max_bytes} byte ceiling"),
            ));
        }
        out_file.write_all(slice).await.map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to write media chunk to disk: {err}"),
            )
        })?;
        written = next_written;
    }
    Ok(written)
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
    required_headers: &HashMap<String, String>,
) -> Result<HeaderMap, TransportError> {
    let mut headers = HeaderMap::new();
    for (k, v) in required_headers {
        let name = HeaderName::from_bytes(k.as_bytes()).map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("invalid presigned header name {k}: {err}"),
            )
        })?;
        let val = HeaderValue::from_str(v).map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("invalid presigned header value: {err}"),
            )
        })?;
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
    TransportError::new(code, format!("streaming media PUT failed: {err}"))
}

fn cancelled_error(direction: &str) -> TransportError {
    TransportError::new(
        CoreErrorCode::Conflict,
        format!("media {direction} cancelled"),
    )
}
