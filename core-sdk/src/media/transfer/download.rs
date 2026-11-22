//! Disk-streaming HTTP/2 media download pipeline with Download-side Image Bomb Guard enforcement.

use std::path::{Path, PathBuf};

use futures_util::StreamExt as _;
use tokio::fs::{self, File};
use tokio::io::AsyncWriteExt as _;
use tracing::warn;
use uuid::Uuid;

use crate::media::image_guard::{
    ImageGuardScope, ImageTransferDirection, MAX_MEDIA_FILE_BYTES, MAX_THUMBNAIL_BYTES,
    is_raster_image_mime, validate_image_dimensions_async,
};
use crate::storage::MediaCacheRow;
use crate::transport::{
    CoreErrorCode, MediaDownloadUrlResponse, MediaTransferState, TransportError,
};

use super::{MediaTransferService, STREAM_CHUNK_BYTES};

impl MediaTransferService {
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
        let info = self
            .fetch_download_info(conversation_id, media_id, now_ms)
            .await?;
        let target_url = select_download_url(&info, is_thumbnail)?;
        let (part_path, final_path, max_bytes) = self
            .prepare_download_paths(media_id, &info.file_name, is_thumbnail)
            .await?;

        let downloaded_bytes = self
            .download_to_temp_file(
                media_id,
                target_url,
                &part_path,
                info.actual_size_bytes,
                max_bytes,
            )
            .await?;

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

    async fn fetch_download_info(
        &self,
        conversation_id: &str,
        media_id: &str,
        now_ms: i64,
    ) -> Result<MediaDownloadUrlResponse, TransportError> {
        match self.http.get_media_download_url(media_id).await {
            Ok(resp) => Ok(resp),
            Err(err) if err.code() == CoreErrorCode::MediaExpired => {
                self.mark_media_expired(conversation_id, media_id, now_ms)
                    .await?;
                Err(err)
            }
            Err(err) => Err(err),
        }
    }

    async fn download_to_temp_file(
        &self,
        media_id: &str,
        target_url: &str,
        part_path: &Path,
        expected_total: u64,
        max_bytes: u64,
    ) -> Result<u64, TransportError> {
        match self
            .stream_get_to_disk(media_id, target_url, part_path, expected_total, max_bytes)
            .await
        {
            Ok(bytes) => Ok(bytes),
            Err(err) => {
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

    async fn stream_get_to_disk(
        &self,
        media_id: &str,
        download_url: &str,
        dest_part_path: &Path,
        expected_total: u64,
        max_bytes: u64,
    ) -> Result<u64, TransportError> {
        let resp = self.send_download_request(download_url).await?;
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
            written = write_bounded_chunk(&mut out_file, &chunk, written, max_bytes).await?;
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

    async fn send_download_request(
        &self,
        download_url: &str,
    ) -> Result<reqwest::Response, TransportError> {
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
        Ok(resp)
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
}

fn select_download_url(
    info: &MediaDownloadUrlResponse,
    is_thumbnail: bool,
) -> Result<&str, TransportError> {
    if is_thumbnail {
        info.thumbnail_download_url.as_deref().ok_or_else(|| {
            TransportError::new(
                CoreErrorCode::NotFound,
                "thumbnail_download_url absent for media",
            )
        })
    } else {
        Ok(&info.download_url)
    }
}

async fn write_bounded_chunk(
    out_file: &mut File,
    chunk: &[u8],
    mut written: u64,
    max_bytes: u64,
) -> Result<u64, TransportError> {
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
    Ok(written)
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
