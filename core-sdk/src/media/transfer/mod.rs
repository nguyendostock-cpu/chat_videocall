//! Disk-streaming HTTP/2 media transfer (`<= 64 KiB` chunks — never buffers 25 MiB in RAM),
//! streaming SHA-256, 2-way Image Bomb Guard enforcement, `media_cache` tracking & LRU eviction
//! (`WP-07`, `US-012`, `HRK-G2-01`, Sub-Wave 5.1B `M1`).

mod cache;
mod download;
pub mod origin_auth;
mod stream_io;
mod upload;
pub mod validation;

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest as _, Sha256};
use tokio::fs::File;
use tokio::io::AsyncReadExt as _;
use tokio::sync::mpsc;

use crate::storage::LocalStorage;
use crate::transport::{
    CoreErrorCode, HttpClient, MediaTransferState, MediaUsageScope, SdkEvent, TransportError,
};

use stream_io::TransferCancelRegistry;

/// Maximum per-chunk streaming buffer size (`64 KiB` — prevents loading 25 MiB files into RAM).
pub const STREAM_CHUNK_BYTES: usize = 65_536;
/// Connect timeout for outbound S3/R2/LocalFs media HTTP/2 transfers (`5 s`).
pub const MEDIA_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Overall transfer timeout for streaming up to `25 MiB` media files (`300 s`).
pub const MEDIA_STREAM_TIMEOUT: Duration = Duration::from_secs(300);
/// Server retention window (`14 days`) for message-scoped media (`STO-03`).
pub const MESSAGE_MEDIA_TTL_MS: i64 = 14 * 86_400_000;

/// Input descriptor for uploading a local file from disk without copying bytes through FFI.
#[derive(Debug, Clone)]
pub struct UploadMediaParams {
    pub usage_scope: MediaUsageScope,
    pub conversation_id: Option<String>,
    pub local_file_path: PathBuf,
    pub media_kind: String,
    pub generate_thumbnail: bool,
    pub now_ms: i64,
}

/// Completed upload descriptor returned after `/complete` succeeds on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedMediaResult {
    pub media_id: String,
    pub detected_mime: String,
    pub actual_size_bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub sha256_hex: String,
    pub local_path: PathBuf,
    pub thumbnail_path: Option<PathBuf>,
}

/// Computes lowercase hex SHA-256 and exact byte length by streaming a file from disk in
/// `<= 64 KiB` chunks (zero full-file allocation).
pub async fn compute_file_sha256_streaming(path: &Path) -> Result<(String, u64), TransportError> {
    let mut file = File::open(path).await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("failed to open media file for sha256: {err}"),
        )
    })?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; STREAM_CHUNK_BYTES];
    let mut total = 0_u64;

    loop {
        let n = file.read(&mut buf).await.map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to read media file chunk: {err}"),
            )
        })?;
        if n == 0 {
            break;
        }
        if let Some(chunk) = buf.get(..n) {
            hasher.update(chunk);
        }
        total = total.saturating_add(u64::try_from(n).unwrap_or(0));
    }

    Ok((hex::encode(hasher.finalize()), total))
}

/// HTTP/2 disk-streaming media transfer service enforcing 2-way Image Bomb protection and
/// local LRU cache management (`US-012`, `HRK-G2-01`).
#[derive(Clone)]
pub struct MediaTransferService {
    pub(super) http: HttpClient,
    pub(super) stream_client: reqwest::Client,
    pub(super) storage: LocalStorage,
    pub(super) cache_dir: PathBuf,
    cancel_registry: TransferCancelRegistry,
    event_tx: Option<mpsc::Sender<SdkEvent>>,
}

impl fmt::Debug for MediaTransferService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaTransferService")
            .field("cache_dir", &self.cache_dir)
            .field("has_event_sink", &self.event_tx.is_some())
            .finish_non_exhaustive()
    }
}

impl MediaTransferService {
    /// Creates a new media transfer service rooted at `cache_dir`.
    pub fn new(
        http: HttpClient,
        storage: LocalStorage,
        cache_dir: impl Into<PathBuf>,
        event_tx: Option<mpsc::Sender<SdkEvent>>,
    ) -> Result<Self, TransportError> {
        let mut stream_builder = reqwest::Client::builder()
            .connect_timeout(MEDIA_CONNECT_TIMEOUT)
            .timeout(MEDIA_STREAM_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none());
        if http.is_loopback() {
            stream_builder = stream_builder.no_proxy();
        }
        let stream_client = stream_builder.build().map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to build media streaming client: {err}"),
            )
        })?;
        Ok(Self {
            http,
            stream_client,
            storage,
            cache_dir: cache_dir.into(),
            cancel_registry: TransferCancelRegistry::default(),
            event_tx,
        })
    }

    /// Cancels an active upload or download identified by `transfer_id` (`media_id`).
    #[must_use]
    pub fn cancel_transfer(&self, transfer_id: &str) -> bool {
        if validation::validate_media_id(transfer_id).is_err() {
            return false;
        }
        self.cancel_registry.cancel(transfer_id)
    }

    pub(super) fn emit_progress(
        &self,
        media_id: &str,
        transferred_bytes: u64,
        total_bytes: u64,
        state: MediaTransferState,
        local_path: Option<String>,
    ) {
        if let Some(ref tx) = self.event_tx {
            let _ = tx.try_send(SdkEvent::MediaTransferProgress {
                media_id: media_id.to_owned(),
                transferred_bytes,
                total_bytes,
                state,
                local_path,
            });
        }
    }
}

#[cfg(test)]
mod tests;
