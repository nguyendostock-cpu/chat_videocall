//! Disk-streaming HTTP/2 media transfer (`<= 64 KiB` chunks), streaming SHA-256, 2-way Image Bomb
//! Guard enforcement, 0-ms offline staging, `media_cache` tracking & LRU eviction.

mod cache;
mod download;
pub mod origin_auth;
mod stream_io;
mod upload;
mod upload_helpers;
pub mod validation;

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest as _, Sha256};
use tokio::fs::{self, File};
use tokio::io::AsyncReadExt as _;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::media::exif_sanitize::sanitize_image_file_async;
use crate::media::image_guard::{
    ImageGuardScope, MAX_MEDIA_FILE_BYTES, generate_safe_thumbnail_async, is_gif_file,
    is_raster_image_extension,
};
use crate::storage::{LocalStorage, MediaCacheRow};
use crate::transport::{
    CoreErrorCode, HttpClient, MediaTransferState, MediaUsageScope, SdkEvent, TransportError,
};

use stream_io::{TransferCancelRegistry, sanitize_cache_filename, stream_copy_to_part};
use validation::{assert_finalized_cache_path, build_contained_cache_path, validate_media_id};

/// Maximum per-chunk streaming buffer size (`64 KiB` — prevents loading 25 MiB files into RAM).
pub const STREAM_CHUNK_BYTES: usize = 65_536;
/// Connect timeout for outbound S3/R2/LocalFs media HTTP/2 transfers (`5 s`).
pub const MEDIA_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Overall transfer timeout for streaming up to `25 MiB` media files (`300 s`).
pub const MEDIA_STREAM_TIMEOUT: Duration = Duration::from_secs(300);
/// Server retention window (`14 days`) for message-scoped media (`STO-03`).
pub const MESSAGE_MEDIA_TTL_MS: i64 = 14 * 86_400_000;

/// Input descriptor for direct upload of a local file (e.g. avatar or immediate upload).
#[derive(Debug, Clone)]
pub struct UploadMediaParams {
    pub usage_scope: MediaUsageScope,
    pub conversation_id: Option<String>,
    pub local_file_path: PathBuf,
    pub media_kind: String,
    pub generate_thumbnail: bool,
    pub now_ms: i64,
}

/// Input descriptor for 0-ms offline-first staging of an outbound message attachment.
#[derive(Debug, Clone)]
pub struct StageOutboundMediaParams {
    pub client_msg_id: String,
    pub conversation_id: String,
    pub local_file_path: PathBuf,
    pub preserve_original_quality: bool,
    pub now_ms: i64,
}

/// Sanitized & sandbox-staged media artifact ready for immediate local display and async upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedMediaArtifact {
    pub file_name: String,
    pub media_kind: String,
    pub mime_type: String,
    pub staged_path: PathBuf,
    pub thumbnail_path: Option<PathBuf>,
    pub size_bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub sha256_hex: String,
}

/// Input descriptor for the outbox worker uploading a previously staged `SEND_MEDIA` file.
#[derive(Debug, Clone)]
pub struct UploadStagedMediaParams {
    pub client_msg_id: String,
    pub conversation_id: String,
    pub staged_file_path: PathBuf,
    pub file_name: String,
    pub media_kind: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub thumbnail_path: Option<PathBuf>,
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

/// Computes lowercase hex SHA-256 and exact byte length by streaming a file in `<= 64 KiB` chunks.
pub async fn compute_file_sha256_streaming(path: &Path) -> Result<(String, u64), TransportError> {
    let mut file = File::open(path).await.map_err(|e| {
        TransportError::new(CoreErrorCode::InvalidInput, format!("open sha256: {e}"))
    })?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; STREAM_CHUNK_BYTES];
    let mut total = 0_u64;
    loop {
        let n = file.read(&mut buf).await.map_err(|e| {
            TransportError::new(CoreErrorCode::Internal, format!("read sha256: {e}"))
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

/// HTTP/2 disk-streaming media transfer service enforcing 2-way Image Bomb protection, EXIF
/// sanitization, SHA-256 integrity verification, and local LRU cache management.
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
        let mut builder = reqwest::Client::builder()
            .connect_timeout(MEDIA_CONNECT_TIMEOUT)
            .timeout(MEDIA_STREAM_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none());
        if http.is_loopback() {
            builder = builder.no_proxy();
        }
        let stream_client = builder.build().map_err(|e| {
            TransportError::new(CoreErrorCode::Internal, format!("build client: {e}"))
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

    /// Returns the root sandbox media cache directory.
    #[must_use]
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Cancels an active upload or download identified by `transfer_id` (`media_id` or `client_msg_id`).
    #[must_use]
    pub fn cancel_transfer(&self, transfer_id: &str) -> bool {
        if validate_media_id(transfer_id).is_err() {
            return false;
        }
        self.cancel_registry.cancel(transfer_id)
    }

    /// Stages an outbound attachment locally into `self.cache_dir` at `0 ms` (0 network calls).
    pub async fn stage_outbound_media(
        &self,
        params: StageOutboundMediaParams,
    ) -> Result<StagedMediaArtifact, TransportError> {
        validate_media_id(&params.client_msg_id)?;
        upload_helpers::validate_file_size_limit(&params.local_file_path, MAX_MEDIA_FILE_BYTES)
            .await?;
        self.ensure_cache_dir().await?;

        let raw_name = upload_helpers::extract_file_name(&params.local_file_path);
        let is_image = is_raster_image_extension(&params.local_file_path)
            || is_gif_file(&params.local_file_path);
        let artifact = if is_image {
            self.stage_image_artifact(&params, &raw_name).await?
        } else {
            self.stage_non_image_artifact(&params, &raw_name).await?
        };
        self.record_staged_temp_cache(&params, &artifact).await?;
        Ok(artifact)
    }

    async fn stage_image_artifact(
        &self,
        params: &StageOutboundMediaParams,
        raw_name: &str,
    ) -> Result<StagedMediaArtifact, TransportError> {
        let tmp_path = build_contained_cache_path(
            &self.cache_dir,
            &format!("{}_staged_tmp.bin", params.client_msg_id),
        )?;
        let san = sanitize_image_file_async(
            params.local_file_path.clone(),
            tmp_path.clone(),
            ImageGuardScope::MainImage,
            params.preserve_original_quality,
        )
        .await?;
        let final_name = upload_helpers::replace_extension(raw_name, &san.extension);
        let staged_path = build_contained_cache_path(
            &self.cache_dir,
            &format!(
                "{}_staged_{}",
                params.client_msg_id,
                sanitize_cache_filename(&final_name)
            ),
        )?;
        fs::rename(&tmp_path, &staged_path)
            .await
            .map_err(|e| TransportError::new(CoreErrorCode::Internal, format!("stage img: {e}")))?;
        assert_finalized_cache_path(&self.cache_dir, &staged_path)?;

        let thumbnail_path = if san.is_gif {
            None
        } else {
            let tp = build_contained_cache_path(
                &self.cache_dir,
                &format!("{}_thumb.jpg", params.client_msg_id),
            )?;
            Some(
                generate_safe_thumbnail_async(staged_path.clone(), tp, 512)
                    .await?
                    .path,
            )
        };
        let (sha256_hex, size_bytes) = compute_file_sha256_streaming(&staged_path).await?;
        Ok(StagedMediaArtifact {
            file_name: final_name,
            media_kind: "IMAGE".to_owned(),
            mime_type: san.mime_type,
            staged_path,
            thumbnail_path,
            size_bytes,
            width: Some(san.width),
            height: Some(san.height),
            sha256_hex,
        })
    }

    async fn stage_non_image_artifact(
        &self,
        params: &StageOutboundMediaParams,
        raw_name: &str,
    ) -> Result<StagedMediaArtifact, TransportError> {
        let staged_path = build_contained_cache_path(
            &self.cache_dir,
            &format!(
                "{}_staged_{}",
                params.client_msg_id,
                sanitize_cache_filename(raw_name)
            ),
        )?;
        let part_path = build_contained_cache_path(
            &self.cache_dir,
            &format!("{}_stage_{}.part", params.client_msg_id, Uuid::now_v7()),
        )?;
        if let Err(e) = stream_copy_to_part(&params.local_file_path, &part_path).await {
            let _ = fs::remove_file(&part_path).await;
            return Err(e);
        }
        fs::rename(&part_path, &staged_path).await.map_err(|e| {
            TransportError::new(CoreErrorCode::Internal, format!("stage file: {e}"))
        })?;
        assert_finalized_cache_path(&self.cache_dir, &staged_path)?;
        let (sha256_hex, size_bytes) = compute_file_sha256_streaming(&staged_path).await?;
        let (media_kind, mime_type) = infer_non_image_kind_and_mime(&params.local_file_path);
        Ok(StagedMediaArtifact {
            file_name: raw_name.to_owned(),
            media_kind: media_kind.to_owned(),
            mime_type: mime_type.to_owned(),
            staged_path,
            thumbnail_path: None,
            size_bytes,
            width: None,
            height: None,
            sha256_hex,
        })
    }

    async fn record_staged_temp_cache(
        &self,
        params: &StageOutboundMediaParams,
        art: &StagedMediaArtifact,
    ) -> Result<(), TransportError> {
        self.storage
            .writer()
            .upsert_media_cache(MediaCacheRow {
                media_id: params.client_msg_id.clone(),
                conversation_id: Some(params.conversation_id.clone()),
                file_name: art.file_name.clone(),
                mime_type: art.mime_type.clone(),
                size_bytes: i64::try_from(art.size_bytes).unwrap_or(i64::MAX),
                width: art.width.map(i64::from),
                height: art.height.map(i64::from),
                local_path: Some(art.staged_path.to_string_lossy().into_owned()),
                thumbnail_path: art
                    .thumbnail_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
                download_status: "READY".to_owned(),
                last_accessed_at_ms: params.now_ms,
                media_kind: art.media_kind.clone(),
                usage_scope: "MESSAGE".to_owned(),
                origin_kind: "STAGED_OUTBOX".to_owned(),
                expires_at_ms: None,
                sha256_hex: Some(art.sha256_hex.clone()),
                is_encrypted: false,
                pinned: true,
            })
            .await?;
        Ok(())
    }

    pub(super) async fn ensure_cache_dir(&self) -> Result<(), TransportError> {
        fs::create_dir_all(&self.cache_dir)
            .await
            .map_err(|e| TransportError::new(CoreErrorCode::Internal, format!("mkdir cache: {e}")))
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

fn infer_non_image_kind_and_mime(path: &Path) -> (&'static str, &'static str) {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mp4") => ("VIDEO", "video/mp4"),
        Some("mov") => ("VIDEO", "video/quicktime"),
        Some("webm") => ("VIDEO", "video/webm"),
        Some("mkv") => ("VIDEO", "video/x-matroska"),
        Some("mp3") => ("AUDIO", "audio/mpeg"),
        Some("ogg" | "opus") => ("AUDIO", "audio/ogg"),
        Some("wav") => ("AUDIO", "audio/wav"),
        Some("m4a") => ("AUDIO", "audio/mp4"),
        Some("pdf") => ("FILE", "application/pdf"),
        _ => ("FILE", "application/octet-stream"),
    }
}

#[cfg(test)]
mod tests;
