//! Disk-streaming Media upload/download (file-path only across FFI; zero 25 MiB buffer copies) & LRU eviction.

use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use crate::media::{UploadMediaParams, is_raster_image_extension};
use crate::sync::OutboundMediaMeta;
use crate::transport::MediaUsageScope;

use super::dto_chat::{MediaMetadataDto, MessageDto, MessageTypeDto};
use super::error::CoreError;
use super::phase4_disk_probe::probe_and_evict_if_low_disk;
use super::runtime::get_runtime;

const SQL_FIND_MEDIA_CONVERSATION: &str =
    "SELECT conversation_id FROM media_cache WHERE media_id = ?1";

/// Uploads a local file from disk (2-way Image Bomb Guard + `<= 64 KiB` HTTP/2 streaming) and
/// enqueues a `MEDIA` message into the offline outbox (`US-012`).
pub async fn send_media_file(
    conv_id: String,
    local_file_path: String,
    caption: Option<String>,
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
    let outbound_meta = OutboundMediaMeta {
        media_id: uploaded.media_id.clone(),
        file_name,
        mime_type: uploaded.detected_mime.clone(),
        size_bytes: uploaded.actual_size_bytes,
        width: uploaded.width.unwrap_or(0),
        height: uploaded.height.unwrap_or(0),
        has_thumbnail: uploaded.thumbnail_path.is_some(),
        local_file_path: Some(local_file_path),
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
        timeline_epoch: 1,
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

/// Downloads a media object directly to the local cache directory via streaming HTTP/2 + Image Bomb Guard.
pub async fn download_media_file(media_id: String) -> Result<String, CoreError> {
    if media_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let lookup_id = media_id.clone();
    let conv_id = rt
        .storage()
        .reader()
        .execute(move |conn| {
            let found: Option<String> = conn
                .query_row(SQL_FIND_MEDIA_CONVERSATION, params![lookup_id], |r| {
                    r.get(0)
                })
                .optional()?;
            Ok(found)
        })
        .await?
        .unwrap_or_default();

    let _ = probe_and_evict_if_low_disk(&rt).await;
    let now_ms = Utc::now().timestamp_millis();
    let path = rt
        .media()
        .download_media_file(&conv_id, &media_id, false, now_ms)
        .await?;
    let _ = probe_and_evict_if_low_disk(&rt).await;
    Ok(path.to_string_lossy().into_owned())
}

/// Evicts oldest cached media files from disk in LRU order until at least `target_free_bytes` are freed.
pub async fn evict_media_cache_lru(target_free_bytes: u64) -> Result<u64, CoreError> {
    let rt = get_runtime()?;
    let freed = rt.media().evict_lru_cache(target_free_bytes).await?;
    Ok(freed)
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
