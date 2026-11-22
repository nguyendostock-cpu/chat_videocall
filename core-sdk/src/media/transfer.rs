//! Disk-streaming HTTP/2 media transfer (`<= 64 KiB` chunks — never buffers 25 MiB in RAM),
//! streaming SHA-256, 2-way Image Bomb Guard enforcement, `media_cache` tracking & LRU eviction
//! (`WP-07`, `US-012`, `HRK-G2-01`).

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt as _;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use sha2::{Digest as _, Sha256};
use tokio::fs::{self, File};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::mpsc;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::media::image_guard::{
    ImageGuardScope, ImageTransferDirection, MAX_AVATAR_FILE_BYTES, MAX_MEDIA_FILE_BYTES,
    MAX_THUMBNAIL_BYTES, generate_safe_thumbnail_async, is_raster_image_extension,
    is_raster_image_mime, validate_image_dimensions_async,
};
use crate::storage::{LocalStorage, MediaCacheRow};
use crate::transport::{
    CoreErrorCode, HttpClient, MediaTransferState, MediaUsageScope, PresignMediaUploadRequest,
    SdkEvent, TransportError,
};

/// Maximum per-chunk streaming buffer size (`64 KiB` — prevents loading 25 MiB files into RAM).
pub const STREAM_CHUNK_BYTES: usize = 65_536;
/// Connect timeout for outbound S3/R2/LocalFs media HTTP/2 transfers (`5 s`).
pub const MEDIA_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Overall transfer timeout for streaming up to `25 MiB` media files (`300 s`).
pub const MEDIA_STREAM_TIMEOUT: Duration = Duration::from_secs(300);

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

struct PreparedUploadArtifact {
    file_name: String,
    sha256_hex: String,
    size_bytes: u64,
    width: Option<u32>,
    height: Option<u32>,
    thumbnail: Option<crate::media::image_guard::GeneratedThumbnail>,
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

    let digest = hasher.finalize();
    Ok((hex::encode(digest), total))
}

/// HTTP/2 disk-streaming media transfer service enforcing 2-way Image Bomb protection and
/// local LRU cache management (`US-012`, `HRK-G2-01`).
#[derive(Clone)]
pub struct MediaTransferService {
    http: HttpClient,
    stream_client: reqwest::Client,
    storage: LocalStorage,
    cache_dir: PathBuf,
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
        let stream_client = reqwest::Client::builder()
            .connect_timeout(MEDIA_CONNECT_TIMEOUT)
            .timeout(MEDIA_STREAM_TIMEOUT)
            .build()
            .map_err(|err| {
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
            event_tx,
        })
    }

    /// Executes the 3-step media upload pipeline (`presign-upload` -> `<= 64 KiB` disk stream PUT
    /// -> `/complete`), running the Upload-side Image Bomb Guard (`<= 8192x8192`) before decode.
    pub async fn upload_media_file(
        &self,
        params: UploadMediaParams,
    ) -> Result<UploadedMediaResult, TransportError> {
        let prepared = self.prepare_upload_artifact(&params).await?;

        let idempotency_key = Uuid::now_v7().to_string();
        let presign = self
            .http
            .presign_media_upload(
                &PresignMediaUploadRequest {
                    usage_scope: params.usage_scope,
                    conversation_id: params.conversation_id.clone(),
                    file_name: prepared.file_name.clone(),
                    declared_size_bytes: prepared.size_bytes,
                    media_kind: params.media_kind.clone(),
                    sha256_hex: prepared.sha256_hex.clone(),
                    width: prepared.width,
                    height: prepared.height,
                    has_thumbnail: prepared.thumbnail.is_some(),
                    thumbnail_size_bytes: prepared.thumbnail.as_ref().map(|t| t.size_bytes),
                },
                &idempotency_key,
            )
            .await?;

        if let Err(err) = self
            .stream_put_file(
                &presign.media_id,
                &presign.upload_url,
                &presign.required_headers,
                &params.local_file_path,
                prepared.size_bytes,
            )
            .await
        {
            self.emit_progress(
                &presign.media_id,
                0,
                prepared.size_bytes,
                MediaTransferState::Failed,
                None,
            );
            return Err(err);
        }

        if let (Some(thumb), Some(thumb_url)) = (
            prepared.thumbnail.as_ref(),
            presign.thumbnail_upload_url.as_deref(),
        ) {
            self.stream_put_file(
                &presign.media_id,
                thumb_url,
                &presign.thumbnail_required_headers,
                &thumb.path,
                thumb.size_bytes,
            )
            .await?;
        }

        let completed = self.http.complete_media_upload(&presign.media_id).await?;
        let local_path_str = params.local_file_path.to_string_lossy().into_owned();
        if let Some(conv_id) = params.conversation_id {
            self.storage
                .writer()
                .upsert_media_cache(MediaCacheRow {
                    media_id: completed.media_id.clone(),
                    conversation_id: conv_id,
                    file_name: prepared.file_name,
                    mime_type: completed.detected_mime.clone(),
                    size_bytes: i64::try_from(completed.actual_size_bytes).unwrap_or(i64::MAX),
                    width: prepared.width.map(i64::from),
                    height: prepared.height.map(i64::from),
                    local_path: Some(local_path_str.clone()),
                    thumbnail_path: prepared
                        .thumbnail
                        .as_ref()
                        .map(|t| t.path.to_string_lossy().into_owned()),
                    download_status: "READY".to_owned(),
                    last_accessed_at_ms: params.now_ms,
                })
                .await?;
        }

        self.emit_progress(
            &completed.media_id,
            completed.actual_size_bytes,
            completed.actual_size_bytes,
            MediaTransferState::Completed,
            Some(local_path_str),
        );

        Ok(UploadedMediaResult {
            media_id: completed.media_id,
            detected_mime: completed.detected_mime,
            actual_size_bytes: completed.actual_size_bytes,
            width: prepared.width,
            height: prepared.height,
            sha256_hex: prepared.sha256_hex,
            local_path: params.local_file_path,
            thumbnail_path: prepared.thumbnail.map(|t| t.path),
        })
    }

    async fn prepare_upload_artifact(
        &self,
        params: &UploadMediaParams,
    ) -> Result<PreparedUploadArtifact, TransportError> {
        let meta = fs::metadata(&params.local_file_path).await.map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("cannot stat upload file: {err}"),
            )
        })?;
        let max_allowed = match params.usage_scope {
            MediaUsageScope::Message => MAX_MEDIA_FILE_BYTES,
            MediaUsageScope::Avatar => MAX_AVATAR_FILE_BYTES,
        };
        if meta.len() == 0 {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "cannot upload empty file",
            ));
        }
        if meta.len() > max_allowed {
            return Err(TransportError::new(
                CoreErrorCode::PayloadTooLarge,
                format!(
                    "upload file ({} bytes) exceeds limit {} bytes",
                    meta.len(),
                    max_allowed
                ),
            ));
        }

        let is_image = params.media_kind.eq_ignore_ascii_case("IMAGE")
            || is_raster_image_extension(&params.local_file_path);

        let mut width = None;
        let mut height = None;
        let mut thumbnail = None;

        if is_image {
            let dims = validate_image_dimensions_async(
                params.local_file_path.clone(),
                ImageGuardScope::MainImage,
                ImageTransferDirection::Upload,
            )
            .await?;
            width = Some(dims.width);
            height = Some(dims.height);

            if params.generate_thumbnail {
                fs::create_dir_all(&self.cache_dir).await.map_err(|err| {
                    TransportError::new(
                        CoreErrorCode::Internal,
                        format!("failed to create media cache dir: {err}"),
                    )
                })?;
                let thumb_path = self.cache_dir.join(format!("thumb_{}.jpg", Uuid::now_v7()));
                thumbnail = Some(
                    generate_safe_thumbnail_async(params.local_file_path.clone(), thumb_path, 512)
                        .await?,
                );
            }
        }

        let (sha256_hex, size_bytes) =
            compute_file_sha256_streaming(&params.local_file_path).await?;
        let file_name = params
            .local_file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("attachment.bin")
            .to_owned();

        Ok(PreparedUploadArtifact {
            file_name,
            sha256_hex,
            size_bytes,
            width,
            height,
            thumbnail,
        })
    }

    /// Downloads a media object or thumbnail directly to disk (`<= 64 KiB` streaming chunks),
    /// verifies image dimensions on the Download path via `image_guard` (`HRK-G2-01`) **before**
    /// exposing the file (deleting any image bomb immediately), and updates `media_cache`.
    pub async fn download_media_file(
        &self,
        conversation_id: &str,
        media_id: &str,
        is_thumbnail: bool,
        now_ms: i64,
    ) -> Result<PathBuf, TransportError> {
        let info = match self.http.get_media_download_url(media_id).await {
            Ok(resp) => resp,
            Err(err) if err.code() == CoreErrorCode::MediaExpired => {
                self.mark_media_expired(conversation_id, media_id, now_ms)
                    .await?;
                return Err(err);
            }
            Err(err) => return Err(err),
        };

        let target_url = if is_thumbnail {
            info.thumbnail_download_url.as_deref().ok_or_else(|| {
                TransportError::new(
                    CoreErrorCode::NotFound,
                    "thumbnail_download_url absent for media",
                )
            })?
        } else {
            &info.download_url
        };

        let (part_path, final_path, max_bytes) = self
            .prepare_download_paths(media_id, &info.file_name, is_thumbnail)
            .await?;

        let downloaded_bytes = match self
            .stream_get_to_disk(
                media_id,
                target_url,
                &part_path,
                info.actual_size_bytes,
                max_bytes,
            )
            .await
        {
            Ok(bytes) => bytes,
            Err(err) => {
                let _ = fs::remove_file(&part_path).await;
                self.emit_progress(
                    media_id,
                    0,
                    info.actual_size_bytes,
                    MediaTransferState::Failed,
                    None,
                );
                return Err(err);
            }
        };

        let (verified_width, verified_height) = self
            .verify_downloaded_image(
                media_id,
                &part_path,
                &info.detected_mime,
                is_thumbnail,
                info.actual_size_bytes,
            )
            .await?;

        fs::rename(&part_path, &final_path).await.map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to finalize cached media file: {err}"),
            )
        })?;

        let final_path_str = final_path.to_string_lossy().into_owned();
        self.storage
            .writer()
            .upsert_media_cache(MediaCacheRow {
                media_id: media_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                file_name: info.file_name,
                mime_type: info.detected_mime,
                size_bytes: i64::try_from(downloaded_bytes).unwrap_or(i64::MAX),
                width: verified_width,
                height: verified_height,
                local_path: (!is_thumbnail).then(|| final_path_str.clone()),
                thumbnail_path: is_thumbnail.then(|| final_path_str.clone()),
                download_status: "READY".to_owned(),
                last_accessed_at_ms: now_ms,
            })
            .await?;

        self.emit_progress(
            media_id,
            downloaded_bytes,
            downloaded_bytes,
            MediaTransferState::Completed,
            Some(final_path_str),
        );

        Ok(final_path)
    }

    async fn prepare_download_paths(
        &self,
        media_id: &str,
        file_name: &str,
        is_thumbnail: bool,
    ) -> Result<(PathBuf, PathBuf, u64), TransportError> {
        fs::create_dir_all(&self.cache_dir).await.map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to create cache dir: {err}"),
            )
        })?;
        let suffix = if is_thumbnail { "thumb" } else { "file" };
        let part_path = self
            .cache_dir
            .join(format!("{media_id}_{suffix}_{}.part", Uuid::now_v7()));
        let final_path = self.cache_dir.join(format!(
            "{media_id}_{suffix}_{}",
            sanitize_cache_filename(file_name)
        ));
        let max_bytes = if is_thumbnail {
            MAX_THUMBNAIL_BYTES
        } else {
            MAX_MEDIA_FILE_BYTES
        };
        Ok((part_path, final_path, max_bytes))
    }

    async fn verify_downloaded_image(
        &self,
        media_id: &str,
        part_path: &Path,
        detected_mime: &str,
        is_thumbnail: bool,
        expected_total: u64,
    ) -> Result<(Option<i64>, Option<i64>), TransportError> {
        if !is_thumbnail && !is_raster_image_mime(detected_mime) {
            return Ok((None, None));
        }
        let scope = if is_thumbnail {
            ImageGuardScope::Thumbnail
        } else {
            ImageGuardScope::MainImage
        };
        match validate_image_dimensions_async(
            part_path.to_path_buf(),
            scope,
            ImageTransferDirection::Download,
        )
        .await
        {
            Ok(dims) => Ok((Some(i64::from(dims.width)), Some(i64::from(dims.height)))),
            Err(err) => {
                warn!(
                    target: "core_sdk::media::transfer",
                    media_id,
                    is_thumbnail,
                    error_code = err.code().as_str(),
                    "deleting downloaded file after Image Bomb Guard rejection"
                );
                let _ = fs::remove_file(part_path).await;
                self.emit_progress(
                    media_id,
                    0,
                    expected_total,
                    MediaTransferState::Failed,
                    None,
                );
                Err(err)
            }
        }
    }

    /// Evicts oldest-accessed cached media files in LRU order (`idx_media_cache_lru`) until at
    /// least `target_free_bytes` have been reclaimed from disk.
    pub async fn evict_lru_cache(&self, target_free_bytes: u64) -> Result<u64, TransportError> {
        if target_free_bytes == 0 {
            return Ok(0);
        }

        let candidates = self
            .storage
            .reader()
            .execute(|conn| {
                let mut stmt = conn.prepare_cached(
                    "SELECT media_id, conversation_id, file_name, mime_type, size_bytes,
                            width, height, local_path, thumbnail_path, download_status,
                            last_accessed_at_ms
                     FROM media_cache
                     WHERE download_status = 'READY'
                     ORDER BY last_accessed_at_ms ASC",
                )?;
                let mut rows = Vec::new();
                let iter = stmt.query_map([], |r| {
                    Ok(MediaCacheRow {
                        media_id: r.get(0)?,
                        conversation_id: r.get(1)?,
                        file_name: r.get(2)?,
                        mime_type: r.get(3)?,
                        size_bytes: r.get(4)?,
                        width: r.get(5)?,
                        height: r.get(6)?,
                        local_path: r.get(7)?,
                        thumbnail_path: r.get(8)?,
                        download_status: r.get(9)?,
                        last_accessed_at_ms: r.get(10)?,
                    })
                })?;
                for row in iter {
                    rows.push(row?);
                }
                Ok(rows)
            })
            .await?;

        let mut freed = 0_u64;
        for mut row in candidates {
            if freed >= target_free_bytes {
                break;
            }
            let mut row_freed = 0_u64;
            if let Some(ref local) = row.local_path {
                row_freed = row_freed.saturating_add(remove_file_if_exists(Path::new(local)).await);
            }
            if let Some(ref thumb) = row.thumbnail_path {
                row_freed = row_freed.saturating_add(remove_file_if_exists(Path::new(thumb)).await);
            }
            if row_freed == 0 {
                row_freed = u64::try_from(row.size_bytes.max(0)).unwrap_or(0);
            }
            row.local_path = None;
            row.thumbnail_path = None;
            "NOT_DOWNLOADED".clone_into(&mut row.download_status);
            self.storage.writer().upsert_media_cache(row).await?;
            freed = freed.saturating_add(row_freed);
        }

        debug!(
            target: "core_sdk::media::transfer",
            target_free_bytes,
            freed_bytes = freed,
            "completed media_cache LRU eviction"
        );
        Ok(freed)
    }

    async fn stream_put_file(
        &self,
        media_id: &str,
        upload_url: &str,
        required_headers: &HashMap<String, String>,
        file_path: &Path,
        total_bytes: u64,
    ) -> Result<(), TransportError> {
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

        let file = File::open(file_path).await.map_err(|err| {
            TransportError::new(
                CoreErrorCode::InvalidInput,
                format!("cannot open file for streaming PUT: {err}"),
            )
        })?;

        let stream = futures_util::stream::try_unfold(file, |mut f| async move {
            let mut buf = vec![0_u8; STREAM_CHUNK_BYTES];
            let n = f.read(&mut buf).await?;
            if n == 0 {
                Ok::<Option<(Bytes, File)>, std::io::Error>(None)
            } else {
                buf.truncate(n);
                Ok(Some((Bytes::from(buf), f)))
            }
        });

        self.emit_progress(
            media_id,
            0,
            total_bytes,
            MediaTransferState::InProgress,
            None,
        );

        let resp = self
            .stream_client
            .put(upload_url)
            .headers(headers)
            .header(reqwest::header::CONTENT_LENGTH, total_bytes)
            .body(reqwest::Body::wrap_stream(stream))
            .send()
            .await
            .map_err(|err| {
                let code = if err.is_timeout() || err.is_connect() {
                    CoreErrorCode::ServiceUnavailable
                } else {
                    CoreErrorCode::Internal
                };
                TransportError::new(code, format!("streaming media PUT failed: {err}"))
            })?;

        if !resp.status().is_success() {
            return Err(TransportError::new(
                CoreErrorCode::from_http_status(resp.status().as_u16()),
                format!(
                    "presigned upload rejected with HTTP {}",
                    resp.status().as_u16()
                ),
            ));
        }

        self.emit_progress(
            media_id,
            total_bytes,
            total_bytes,
            MediaTransferState::InProgress,
            None,
        );
        Ok(())
    }

    async fn stream_get_to_disk(
        &self,
        media_id: &str,
        download_url: &str,
        dest_part_path: &Path,
        expected_total: u64,
        max_bytes: u64,
    ) -> Result<u64, TransportError> {
        let resp = self
            .stream_client
            .get(download_url)
            .send()
            .await
            .map_err(|err| {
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

        let mut out_file = File::create(dest_part_path).await.map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to create download temp file: {err}"),
            )
        })?;

        let mut stream = resp.bytes_stream();
        let mut written = 0_u64;

        while let Some(chunk_res) = stream.next().await {
            let chunk = chunk_res.map_err(|err| {
                TransportError::new(
                    CoreErrorCode::ServiceUnavailable,
                    format!("media stream read error: {err}"),
                )
            })?;

            // Write in bounded <= 64 KiB slices
            for slice in chunk.chunks(STREAM_CHUNK_BYTES) {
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

            self.emit_progress(
                media_id,
                written,
                expected_total.max(written),
                MediaTransferState::InProgress,
                None,
            );
        }

        out_file.flush().await.map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to flush downloaded media file: {err}"),
            )
        })?;
        Ok(written)
    }

    async fn mark_media_expired(
        &self,
        conversation_id: &str,
        media_id: &str,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        self.storage
            .writer()
            .upsert_media_cache(MediaCacheRow {
                media_id: media_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                file_name: "expired".to_owned(),
                mime_type: "application/octet-stream".to_owned(),
                size_bytes: 0,
                width: None,
                height: None,
                local_path: None,
                thumbnail_path: None,
                download_status: "EXPIRED".to_owned(),
                last_accessed_at_ms: now_ms,
            })
            .await?;
        Ok(())
    }

    fn emit_progress(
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

async fn remove_file_if_exists(path: &Path) -> u64 {
    let size = fs::metadata(path).await.map_or(0, |m| m.len());
    if fs::remove_file(path).await.is_ok() {
        size
    } else {
        0
    }
}

fn sanitize_cache_filename(name: &str) -> String {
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sha2::{Digest as _, Sha256};
    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    use crate::media::image_guard::test_helpers::write_synthetic_png_header;
    use crate::secrets::{KeyringSecretStore, SecretString};
    use crate::storage::{
        ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
        MediaCacheRow,
    };
    use crate::transport::{CoreErrorCode, HttpClient, HttpClientConfig};

    use super::{MediaTransferService, compute_file_sha256_streaming};

    async fn read_http_head_and_body(socket: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
        let mut buf = Vec::with_capacity(8192);
        let mut tmp = [0_u8; 4096];
        let mut body_start = None;
        let mut content_len = 0_usize;

        loop {
            let n = socket.read(&mut tmp).await.expect("read");
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if body_start.is_none()
                && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
            {
                let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                content_len = head
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        if k.eq_ignore_ascii_case("content-length") {
                            v.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                body_start = Some(pos + 4);
            }
            if let Some(start) = body_start
                && buf.len() >= start + content_len
            {
                break;
            }
        }
        let start = body_start.unwrap_or(buf.len());
        let head = String::from_utf8_lossy(&buf[..start]).into_owned();
        let body = buf[start..].to_vec();
        (head, body)
    }

    async fn setup_storage(dir: &tempfile::TempDir) -> LocalStorage {
        let db_path = dir.path().join("media_test.db");
        let factory =
            DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
        let storage = factory.open_storage().expect("open storage");
        storage
            .writer()
            .upsert_conversation(ConversationRow {
                id: "conv-m".to_owned(),
                conv_type: "DIRECT".to_owned(),
                title: Some("Media".to_owned()),
                avatar_media_id: None,
                my_role: "MEMBER".to_owned(),
                current_epoch: 1,
                server_head_seq: 0,
                last_read_seq_id: 0,
                unread_count: 0,
                muted_until_ms: None,
                last_message_preview: None,
                last_message_at_ms: Some(1_000),
                updated_at_ms: 1_000,
            })
            .await
            .expect("upsert conv");
        storage
    }

    #[tokio::test]
    async fn streaming_sha256_matches_multi_chunk_file_digest() {
        // Arrange: 150 KiB (> 2 chunks of 64 KiB)
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("chunked.bin");
        let payload: Vec<u8> = (0..153_600_usize)
            .map(|i| u8::try_from(i % 251).expect("mod 251 fits u8"))
            .collect();
        tokio::fs::write(&path, &payload).await.expect("write");
        let expected_hex = hex::encode(Sha256::digest(&payload));

        // Act
        let (digest, size) = compute_file_sha256_streaming(&path)
            .await
            .expect("sha256 stream");

        // Assert
        assert_eq!(size, 153_600);
        assert_eq!(digest, expected_hex);
    }

    #[tokio::test]
    async fn download_rejects_image_bomb_8193x100_and_deletes_temp_file_from_disk() {
        // Arrange
        let dir = tempdir().expect("tempdir");
        let cache_dir = dir.path().join("cache");
        let bomb_src = dir.path().join("srv_bomb.png");
        write_synthetic_png_header(&bomb_src, 8_193, 100);
        let bomb_bytes = tokio::fs::read(&bomb_src).await.expect("read bomb");

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let bomb_bytes_srv = bomb_bytes.clone();

        let srv = tokio::spawn(async move {
            for _ in 0..2_usize {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let (head, _) = read_http_head_and_body(&mut sock).await;
                if head.starts_with("GET /api/v1/media/m-bomb/download-url ") {
                    let body = format!(
                        r#"{{"download_url":"http://{addr}/s3/bomb.png","detected_mime":"image/png","file_name":"bomb.png","actual_size_bytes":{}}}"#,
                        bomb_bytes_srv.len()
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    sock.write_all(resp.as_bytes()).await.expect("write json");
                } else if head.starts_with("GET /s3/bomb.png ") {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bomb_bytes_srv.len()
                    );
                    sock.write_all(header.as_bytes()).await.expect("write hdr");
                    sock.write_all(&bomb_bytes_srv).await.expect("write body");
                }
            }
        });

        let storage = setup_storage(&dir).await;
        let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("media-bomb"));
        let http = HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets)
            .expect("http");
        http.set_session_credentials(Some(SecretString::new("jwt")), Some("dev-1".to_owned()));
        let svc = MediaTransferService::new(http, storage, &cache_dir, None).expect("svc");

        // Act
        let err = svc
            .download_media_file("conv-m", "m-bomb", false, 5_000)
            .await
            .expect_err("download bomb must be rejected");
        srv.await.expect("srv");

        // Assert: rejected AND cache_dir contains zero lingering files!
        assert_eq!(err.code(), CoreErrorCode::InvalidInput);
        assert_eq!(err.user_hint_key(), "error.media.image_dimensions_exceeded");
        let remaining: Vec<_> = std::fs::read_dir(&cache_dir)
            .expect("read cache dir")
            .collect();
        assert!(
            remaining.is_empty(),
            "rejected image bomb file must be deleted from disk"
        );
    }

    #[tokio::test]
    async fn download_marks_media_expired_on_http_410_and_lru_evicts_oldest_files() {
        // Arrange
        let dir = tempdir().expect("tempdir");
        let cache_dir = dir.path().join("cache");
        tokio::fs::create_dir_all(&cache_dir).await.expect("mkdir");

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let _ = read_http_head_and_body(&mut sock).await;
            let body = r#"{"error_code":"MEDIA_EXPIRED","message":"expired","request_id":"r410","retry_after_secs":null}"#;
            let resp = format!(
                "HTTP/1.1 410 Gone\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.expect("write 410");
        });

        let storage = setup_storage(&dir).await;
        let old_file = cache_dir.join("old.bin");
        let new_file = cache_dir.join("new.bin");
        tokio::fs::write(&old_file, vec![1_u8; 4_096])
            .await
            .expect("write old");
        tokio::fs::write(&new_file, vec![2_u8; 4_096])
            .await
            .expect("write new");

        storage
            .writer()
            .upsert_media_cache(MediaCacheRow {
                media_id: "m-old".to_owned(),
                conversation_id: "conv-m".to_owned(),
                file_name: "old.bin".to_owned(),
                mime_type: "application/octet-stream".to_owned(),
                size_bytes: 4_096,
                width: None,
                height: None,
                local_path: Some(old_file.to_string_lossy().into_owned()),
                thumbnail_path: None,
                download_status: "READY".to_owned(),
                last_accessed_at_ms: 1_000,
            })
            .await
            .expect("seed old");
        storage
            .writer()
            .upsert_media_cache(MediaCacheRow {
                media_id: "m-new".to_owned(),
                conversation_id: "conv-m".to_owned(),
                file_name: "new.bin".to_owned(),
                mime_type: "application/octet-stream".to_owned(),
                size_bytes: 4_096,
                width: None,
                height: None,
                local_path: Some(new_file.to_string_lossy().into_owned()),
                thumbnail_path: None,
                download_status: "READY".to_owned(),
                last_accessed_at_ms: 9_000,
            })
            .await
            .expect("seed new");

        let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("media-lru"));
        let http = HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets)
            .expect("http");
        http.set_session_credentials(Some(SecretString::new("jwt")), Some("dev-1".to_owned()));
        let svc = MediaTransferService::new(http, storage.clone(), &cache_dir, None).expect("svc");

        // Act
        let expired_err = svc
            .download_media_file("conv-m", "m-gone", false, 5_000)
            .await
            .expect_err("410 must error");
        srv.await.expect("srv");
        let freed = svc.evict_lru_cache(4_096).await.expect("evict lru");

        let expired_status: String = storage
            .reader()
            .execute(|conn| {
                let s: String = conn.query_row(
                    "SELECT download_status FROM media_cache WHERE media_id = 'm-gone'",
                    [],
                    |r| r.get(0),
                )?;
                Ok(s)
            })
            .await
            .expect("query expired status");

        // Assert
        assert_eq!(expired_err.code(), CoreErrorCode::MediaExpired);
        assert_eq!(expired_status, "EXPIRED");
        assert_eq!(freed, 4_096);
        assert!(!old_file.exists(), "oldest cached file must be evicted");
        assert!(new_file.exists(), "newer cached file must be retained");
    }
}
