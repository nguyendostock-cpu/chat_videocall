//! Disk-streaming HTTP/2 media download pipeline with cache-hit short-circuit, fail-closed E2EE
//! dispatch, SHA-256 verification, and Download-side Image Bomb Guard (`HRK-G2-01`, Wave 5.3).

use std::path::{Path, PathBuf};

use tokio::fs;
use tracing::warn;
use uuid::Uuid;

use crate::media::image_guard::{
    ImageGuardScope, ImageTransferDirection, MAX_MEDIA_FILE_BYTES, MAX_THUMBNAIL_BYTES,
    is_raster_image_mime, validate_image_dimensions_async,
};
use crate::storage::{MediaCacheRow, is_path_inside_sandbox};
use crate::transport::{
    CoreErrorCode, MediaDownloadUrlResponse, MediaTransferState, TransportError,
};

use super::MediaTransferService;
use super::download_e2ee_helpers::{
    build_plain_cache_row, select_download_url, select_expected_sha256,
};
use super::stream_io::{sanitize_cache_filename, stream_get_to_disk};
use super::validation::{
    assert_finalized_cache_path, build_contained_cache_path, validate_media_id,
};

impl MediaTransferService {
    /// Downloads a media object or thumbnail to disk (`<= 64 KiB` chunks), short-circuiting on a
    /// verified cache hit, enforcing fail-closed E2EE downgrade & missing-key guards, verifying
    /// SHA-256 & Image Bomb Guard, and upserting `media_cache`.
    pub async fn download_media_file(
        &self,
        conversation_id: Option<&str>,
        media_id: &str,
        is_thumbnail: bool,
        now_ms: i64,
    ) -> Result<PathBuf, TransportError> {
        validate_media_id(media_id)?;
        if let Some(hit) = self.try_cache_hit(media_id, is_thumbnail, now_ms).await? {
            return Ok(hit);
        }
        let info = self
            .fetch_download_info(conversation_id, media_id, now_ms)
            .await?;
        if let Some(path) = self
            .try_download_e2ee_or_guard(conversation_id, media_id, is_thumbnail, &info, now_ms)
            .await?
        {
            return Ok(path);
        }
        self.download_plaintext_file(conversation_id, media_id, is_thumbnail, &info, now_ms)
            .await
    }

    async fn download_plaintext_file(
        &self,
        conversation_id: Option<&str>,
        media_id: &str,
        is_thumbnail: bool,
        info: &MediaDownloadUrlResponse,
        now_ms: i64,
    ) -> Result<PathBuf, TransportError> {
        let target_url = select_download_url(info, is_thumbnail)?;
        let expected_sha = select_expected_sha256(info, is_thumbnail);
        let (part, final_path, max_bytes) = self
            .prepare_download_paths(media_id, &info.file_name, is_thumbnail)
            .await?;
        let emit_progress = !is_thumbnail;
        let (bytes, sha) = self
            .download_and_verify_sha256(
                media_id,
                target_url,
                &part,
                info.actual_size_bytes,
                max_bytes,
                expected_sha,
                emit_progress,
            )
            .await?;
        let dims = self
            .verify_downloaded_image(
                media_id,
                &part,
                &info.detected_mime,
                is_thumbnail,
                info.actual_size_bytes,
            )
            .await?;
        fs::rename(&part, &final_path).await.map_err(|e| {
            TransportError::new(CoreErrorCode::Internal, format!("finalize cache: {e}"))
        })?;
        assert_finalized_cache_path(&self.cache_dir, &final_path)?;

        let final_str = final_path.to_string_lossy().into_owned();
        let row = build_plain_cache_row(
            conversation_id,
            media_id,
            info,
            is_thumbnail,
            bytes,
            dims,
            sha,
            &final_str,
            now_ms,
        );
        self.storage.writer().upsert_media_cache(row).await?;
        if emit_progress {
            self.emit_progress(
                media_id,
                bytes,
                bytes,
                MediaTransferState::Completed,
                Some(final_str),
            );
        }
        Ok(final_path)
    }

    async fn try_cache_hit(
        &self,
        media_id: &str,
        is_thumbnail: bool,
        now_ms: i64,
    ) -> Result<Option<PathBuf>, TransportError> {
        let Some(mut row) = self
            .storage
            .reader()
            .get_media_cache_by_id(media_id)
            .await?
        else {
            return Ok(None);
        };
        let path_opt = if is_thumbnail {
            row.thumbnail_path.as_deref()
        } else {
            row.local_path.as_deref()
        };
        let Some(path_str) = path_opt else {
            return Ok(None);
        };
        let path = PathBuf::from(path_str);
        if !is_path_inside_sandbox(&self.cache_dir, &path) {
            return Ok(None);
        }
        let owned = path_str.to_owned();
        let size = u64::try_from(row.size_bytes.max(0)).unwrap_or(0);
        row.last_accessed_at_ms = row.last_accessed_at_ms.max(now_ms);
        self.storage.writer().upsert_media_cache(row).await?;
        if !is_thumbnail {
            self.emit_progress(
                media_id,
                size,
                size,
                MediaTransferState::Completed,
                Some(owned),
            );
        }
        Ok(Some(path))
    }

    async fn fetch_download_info(
        &self,
        conversation_id: Option<&str>,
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

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn download_and_verify_sha256(
        &self,
        media_id: &str,
        target_url: &str,
        part_path: &Path,
        expected_total: u64,
        max_bytes: u64,
        expected_sha256: Option<&str>,
        emit_progress: bool,
    ) -> Result<(u64, String), TransportError> {
        let (cancel_rx, _guard) = self.cancel_registry.register(media_id);
        let res = stream_get_to_disk(
            self,
            media_id,
            target_url,
            part_path,
            expected_total,
            max_bytes,
            cancel_rx,
            emit_progress,
        )
        .await;
        let (written, actual_sha) = match res {
            Ok(pair) => pair,
            Err(err) => {
                self.cleanup_failed_part(media_id, part_path, expected_total, emit_progress)
                    .await;
                return Err(err);
            }
        };
        if let Some(expected) = expected_sha256
            && !actual_sha.eq_ignore_ascii_case(expected)
        {
            warn!(target: "core_sdk::media::transfer", media_id, "sha256 mismatch; deleting part");
            self.cleanup_failed_part(media_id, part_path, expected_total, emit_progress)
                .await;
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "downloaded media sha256 mismatch",
            ));
        }
        Ok((written, actual_sha))
    }

    pub(super) async fn cleanup_failed_part(
        &self,
        media_id: &str,
        part_path: &Path,
        expected_total: u64,
        emit_progress: bool,
    ) {
        let _ = fs::remove_file(part_path).await;
        if emit_progress {
            self.emit_progress(
                media_id,
                0,
                expected_total,
                MediaTransferState::Failed,
                None,
            );
        }
    }

    async fn prepare_download_paths(
        &self,
        media_id: &str,
        file_name: &str,
        is_thumbnail: bool,
    ) -> Result<(PathBuf, PathBuf, u64), TransportError> {
        self.ensure_cache_dir().await?;
        let suffix = if is_thumbnail { "thumb" } else { "file" };
        let part = build_contained_cache_path(
            &self.cache_dir,
            &format!("{media_id}_{suffix}_{}.part", Uuid::now_v7()),
        )?;
        let final_path = build_contained_cache_path(
            &self.cache_dir,
            &format!("{media_id}_{suffix}_{}", sanitize_cache_filename(file_name)),
        )?;
        let max_bytes = if is_thumbnail {
            MAX_THUMBNAIL_BYTES
        } else {
            MAX_MEDIA_FILE_BYTES
        };
        Ok((part, final_path, max_bytes))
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
                warn!(target: "core_sdk::media::transfer", media_id, is_thumbnail, "image bomb rejected");
                self.cleanup_failed_part(media_id, part_path, expected_total, !is_thumbnail)
                    .await;
                Err(err)
            }
        }
    }

    async fn mark_media_expired(
        &self,
        conversation_id: Option<&str>,
        media_id: &str,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        self.storage
            .writer()
            .upsert_media_cache(MediaCacheRow {
                media_id: media_id.to_owned(),
                conversation_id: conversation_id.map(str::to_owned),
                file_name: "expired".to_owned(),
                download_status: "EXPIRED".to_owned(),
                last_accessed_at_ms: now_ms,
                ..MediaCacheRow::default()
            })
            .await?;
        Ok(())
    }
}
