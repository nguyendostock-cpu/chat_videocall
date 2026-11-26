//! Disk-streaming Media upload/download (file-path only across FFI; zero 25 MiB buffer copies),
//! thumbnail retrieval, transfer cancellation, and recoverable LRU eviction (`M1`, `US-012`).
// FRB v2 requires owned parameters at the FFI boundary.
#![allow(clippy::needless_pass_by_value)]

use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use crate::media::{UploadMediaParams, is_raster_image_extension};
use crate::sync::OutboundMediaMeta;
use crate::transport::MediaUsageScope;

use super::dto_chat::{MediaMetadataDto, MessageDto, MessageTypeDto};
use super::error::CoreError;
use super::runtime::{CoreRuntime, get_runtime};

const SQL_FIND_MEDIA_CONV_IN_CACHE: &str =
    "SELECT conversation_id FROM media_cache WHERE media_id = ?1";
const SQL_FIND_MEDIA_CONV_IN_MESSAGES: &str =
    "SELECT conversation_id FROM messages WHERE media_id = ?1 LIMIT 1";

/// Uploads a local file from disk (2-way Image Bomb Guard + `<= 64 KiB` HTTP/2 streaming) and
/// enqueues a `MEDIA` message into the offline outbox (`US-012`).
pub async fn send_media_file(
    conv_id: String,
    local_file_path: String,
    caption: Option<String>,
) -> Result<MessageDto, CoreError> {
    send_media_file_with_options(conv_id, local_file_path, caption, false).await
}

/// Uploads a local file with explicit quality preference (`preserve_original_quality`), copying
/// into the app sandbox cache before recording `media_cache.local_path` (`ATT-06`, `ATT-12`).
pub async fn send_media_file_with_options(
    conv_id: String,
    local_file_path: String,
    caption: Option<String>,
    _preserve_original_quality: bool,
) -> Result<MessageDto, CoreError> {
    if conv_id.trim().is_empty() || local_file_path.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let now_ms = Utc::now().timestamp_millis();
    let path_buf = PathBuf::from(&local_file_path);
    let is_image = is_raster_image_extension(&path_buf);

    let uploaded = rt
        .media()
        .upload_media_file(UploadMediaParams {
            usage_scope: MediaUsageScope::Message,
            conversation_id: Some(conv_id.clone()),
            local_file_path: path_buf.clone(),
            media_kind: infer_media_kind(&path_buf).to_owned(),
            generate_thumbnail: is_image,
            now_ms,
        })
        .await?;

    let sender_id = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    let file_name = path_buf
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment.bin")
        .to_owned();
    let sandbox_path = uploaded.local_path.to_string_lossy().into_owned();
    let outbound_meta = OutboundMediaMeta {
        media_id: uploaded.media_id.clone(),
        file_name,
        mime_type: uploaded.detected_mime.clone(),
        size_bytes: uploaded.actual_size_bytes,
        width: uploaded.width.unwrap_or(0),
        height: uploaded.height.unwrap_or(0),
        has_thumbnail: uploaded.thumbnail_path.is_some(),
        local_file_path: Some(sandbox_path),
    };
    let enqueued = rt
        .outbox()
        .enqueue_media_message(
            &conv_id,
            &sender_id,
            outbound_meta,
            caption.clone(),
            None,
            now_ms,
        )
        .await?;
    rt.spawn_outbox_drain();
    Ok(build_media_message_dto(
        &path_buf, conv_id, sender_id, caption, uploaded, enqueued,
    ))
}

/// Downloads a media object directly to the local sandbox cache via streaming HTTP/2 + Image Bomb
/// Guard (zero silent auto-eviction, cache-hit short-circuit, nullable `conversation_id`).
pub async fn download_media_file(media_id: String) -> Result<String, CoreError> {
    download_media_internal(media_id, false).await
}

/// Downloads a media thumbnail directly to the local sandbox cache via streaming HTTP/2 + Image
/// Bomb Guard (cache-hit short-circuit, preserves `local_path` via `COALESCE`).
pub async fn download_media_thumbnail(media_id: String) -> Result<String, CoreError> {
    download_media_internal(media_id, true).await
}

/// Cancels an active upload or download transfer by `transfer_id` (`media_id`).
pub fn cancel_media_transfer(transfer_id: String) -> Result<bool, CoreError> {
    if transfer_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    Ok(rt.media().cancel_transfer(transfer_id.trim()))
}

/// Evicts oldest recoverable (`< 14d` / `AVATAR`) unpinned cached media files from disk in LRU
/// order until at least `target_free_bytes` are freed (`HRK-W51-06`).
pub async fn evict_media_cache_lru(target_free_bytes: u64) -> Result<u64, CoreError> {
    let rt = get_runtime()?;
    let freed = rt.media().evict_lru_cache(target_free_bytes).await?;
    Ok(freed)
}

async fn download_media_internal(
    media_id: String,
    is_thumbnail: bool,
) -> Result<String, CoreError> {
    if media_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let conv_id = resolve_media_conversation_id(&rt, &media_id).await?;
    let now_ms = Utc::now().timestamp_millis();
    let path = rt
        .media()
        .download_media_file(conv_id.as_deref(), &media_id, is_thumbnail, now_ms)
        .await?;
    Ok(path.to_string_lossy().into_owned())
}

async fn resolve_media_conversation_id(
    rt: &CoreRuntime,
    media_id: &str,
) -> Result<Option<String>, CoreError> {
    let lookup_id = media_id.to_owned();
    let conv_id = rt
        .storage()
        .reader()
        .execute(move |conn| {
            let from_cache: Option<Option<String>> = conn
                .query_row(SQL_FIND_MEDIA_CONV_IN_CACHE, params![&lookup_id], |r| {
                    r.get(0)
                })
                .optional()?;
            if let Some(Some(cid)) = from_cache
                && !cid.trim().is_empty()
            {
                return Ok(Some(cid));
            }
            let from_msg: Option<String> = conn
                .query_row(SQL_FIND_MEDIA_CONV_IN_MESSAGES, params![&lookup_id], |r| {
                    r.get(0)
                })
                .optional()?;
            Ok(from_msg.filter(|cid| !cid.trim().is_empty()))
        })
        .await?;
    Ok(conv_id)
}

fn build_media_message_dto(
    path_buf: &Path,
    conv_id: String,
    sender_id: String,
    caption: Option<String>,
    uploaded: crate::media::UploadedMediaResult,
    enqueued: crate::sync::EnqueuedMessage,
) -> MessageDto {
    let file_name = path_buf
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment.bin")
        .to_owned();
    let media_meta = MediaMetadataDto {
        media_id: uploaded.media_id.clone(),
        file_name,
        mime_type: uploaded.detected_mime,
        size_bytes: uploaded.actual_size_bytes,
        width: uploaded.width.unwrap_or(0),
        height: uploaded.height.unwrap_or(0),
        has_thumbnail: uploaded.thumbnail_path.is_some(),
    };

    MessageDto {
        local_rowid: enqueued.local_rowid,
        server_msg_id: None,
        client_msg_id: Some(enqueued.client_msg_id),
        conversation_id: conv_id,
        sender_id,
        msg_type: MessageTypeDto::Media,
        timeline_epoch: u32::try_from(enqueued.timeline_epoch.max(1)).unwrap_or(1),
        seq_id: None,
        seq_sub_order: 0,
        body_text: caption,
        media_id: Some(uploaded.media_id),
        media: Some(media_meta),
        reply_to_msg_id: None,
        send_status: enqueued.send_status,
        created_at_ms: enqueued.created_at_ms,
        edited_at_ms: None,
        revoked_at_ms: None,
        system_event: None,
        marker_kind: None,
    }
}

fn infer_media_kind(path: &Path) -> &'static str {
    if is_raster_image_extension(path) {
        return "IMAGE";
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("mp4" | "mov" | "webm" | "mkv") => "VIDEO",
        Some("mp3" | "ogg" | "opus" | "wav" | "m4a") => "AUDIO",
        _ => "FILE",
    }
}
