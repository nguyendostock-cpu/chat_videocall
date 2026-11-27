//! Offline-First disk-streaming Media upload/download (file-path only across FFI; zero 25 MiB
//! buffer copies), EXIF/Orientation sanitization, thumbnail retrieval, transfer cancellation,
//! and recoverable LRU eviction (`M1`, Wave 5.2 `M2`, `US-012`).
// FRB v2 requires owned parameters at the FFI boundary.
#![allow(clippy::needless_pass_by_value)]

use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use crate::media::transfer::validation::validate_media_id;
use crate::media::{StageOutboundMediaParams, StagedMediaArtifact};
use crate::storage::safe_remove_sandboxed_file;
use crate::sync::{MAX_TEXT_MESSAGE_BYTES, PAYLOAD_TYPE_SEND_MEDIA, StagedOutboundMedia};

use super::dto_chat::{MediaMetadataDto, MessageDto, MessageTypeDto};
use super::error::{CoreError, CoreErrorCode};
use super::runtime::{CoreRuntime, get_runtime};

const SQL_FIND_MEDIA_CONV_IN_CACHE: &str =
    "SELECT conversation_id FROM media_cache WHERE media_id = ?1";
const SQL_FIND_MEDIA_CONV_IN_MESSAGES: &str =
    "SELECT conversation_id FROM messages WHERE media_id = ?1 LIMIT 1";

/// Stages and enqueues a local file into the offline-first `SEND_MEDIA` outbox at `0 ms`
/// (standard quality: EXIF/GPS strip + orientation bake + `<= 2048px`).
pub async fn send_media_file(
    conv_id: String,
    local_file_path: String,
    caption: Option<String>,
) -> Result<MessageDto, CoreError> {
    send_media_file_with_options(conv_id, local_file_path, caption, false).await
}

/// Offline-first `SEND_MEDIA` entrypoint (`0 ms` perceived latency even when offline):
/// sanitizes/stages the file into `media_cache/`, persists temp `media_cache`, `messages`
/// (`SENDING`, real `timeline_epoch`), and `outbox_queue` (`SEND_MEDIA`, `req.media_id = ""`,
/// `local_file_path = Some(...)`), triggers `spawn_outbox_drain()`, and returns `MessageDto`.
pub async fn send_media_file_with_options(
    conv_id: String,
    local_file_path: String,
    caption: Option<String>,
    preserve_original_quality: bool,
) -> Result<MessageDto, CoreError> {
    if conv_id.trim().is_empty() || local_file_path.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    if let Some(ref cap) = caption
        && cap.len() > MAX_TEXT_MESSAGE_BYTES
    {
        return Err(CoreError::from_code(CoreErrorCode::PayloadTooLarge));
    }
    let rt = get_runtime()?;
    let now_ms = Utc::now().timestamp_millis();
    let client_msg_id = Uuid::now_v7().to_string();
    let staged = rt
        .media()
        .stage_outbound_media(StageOutboundMediaParams {
            client_msg_id: client_msg_id.clone(),
            conversation_id: conv_id.clone(),
            local_file_path: PathBuf::from(&local_file_path),
            preserve_original_quality,
            now_ms,
        })
        .await?;

    let sender_id = rt.current_user_id().unwrap_or_else(|| "self".to_owned());
    let staged_meta = StagedOutboundMedia {
        client_msg_id: client_msg_id.clone(),
        file_name: staged.file_name.clone(),
        mime_type: staged.mime_type.clone(),
        size_bytes: staged.size_bytes,
        width: staged.width.unwrap_or(0),
        height: staged.height.unwrap_or(0),
        has_thumbnail: staged.thumbnail_path.is_some(),
        staged_file_path: staged.staged_path.to_string_lossy().into_owned(),
    };
    let enqueued = match rt
        .outbox()
        .enqueue_staged_media_message(
            &conv_id,
            &sender_id,
            staged_meta,
            caption.clone(),
            None,
            now_ms,
        )
        .await
    {
        Ok(enq) => enq,
        Err(err) => {
            cleanup_failed_staged_enqueue(&rt, &client_msg_id, &staged).await;
            return Err(err.into());
        }
    };
    rt.spawn_outbox_drain();
    Ok(build_staged_media_message_dto(
        conv_id, sender_id, caption, staged, enqueued,
    ))
}

/// Downloads a media object directly to the local sandbox cache via streaming HTTP/2 + SHA-256
/// verification + Image Bomb Guard (cache-hit short-circuit, nullable `conversation_id`).
pub async fn download_media_file(media_id: String) -> Result<String, CoreError> {
    download_media_internal(media_id, false).await
}

/// Downloads a media thumbnail directly to the local sandbox cache via streaming HTTP/2 + SHA-256
/// verification + Image Bomb Guard (cache-hit short-circuit, preserves `local_path` via `COALESCE`).
pub async fn download_media_thumbnail(media_id: String) -> Result<String, CoreError> {
    download_media_internal(media_id, true).await
}

/// Cancels an active upload/download transfer token by `transfer_id` (`media_id` or
/// `client_msg_id`) and, if `transfer_id` matches a pending `SEND_MEDIA` outbox entry not yet
/// committed over WS, atomically deletes it + its uncommitted message + recomputes preview.
pub fn cancel_media_transfer(transfer_id: String) -> Result<bool, CoreError> {
    validate_media_id(&transfer_id)?;
    let rt = get_runtime()?;
    let cancelled_in_flight = rt.media().cancel_transfer(&transfer_id);
    let cancelled_outbox = rt.storage().writer().cancel_pending_outbox_message_sync(
        &transfer_id,
        rt.current_user_id(),
        Some(PAYLOAD_TYPE_SEND_MEDIA.to_owned()),
    )?;

    if let Some(info) = cancelled_outbox {
        let cache_dir = rt.media().cache_dir();
        for maybe_path in [
            info.local_file_path.as_deref(),
            info.media_cache_local_path.as_deref(),
            info.media_cache_thumbnail_path.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            let _ = safe_remove_sandboxed_file(cache_dir, Path::new(maybe_path));
        }
        rt.outbox()
            .notify_conversation_upserted(&info.conversation_id);
        return Ok(true);
    }

    Ok(cancelled_in_flight)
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
    validate_media_id(&media_id)?;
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

async fn cleanup_failed_staged_enqueue(
    rt: &CoreRuntime,
    client_msg_id: &str,
    staged: &StagedMediaArtifact,
) {
    let cache_dir = rt.media().cache_dir();
    let _ = safe_remove_sandboxed_file(cache_dir, &staged.staged_path);
    if let Some(ref thumb) = staged.thumbnail_path {
        let _ = safe_remove_sandboxed_file(cache_dir, thumb);
    }
    let _ = rt
        .storage()
        .writer()
        .delete_media_cache_entry(client_msg_id)
        .await;
}

fn build_staged_media_message_dto(
    conv_id: String,
    sender_id: String,
    caption: Option<String>,
    staged: StagedMediaArtifact,
    enqueued: crate::sync::EnqueuedMessage,
) -> MessageDto {
    let temp_media_id = enqueued.client_msg_id.clone();
    let media_meta = MediaMetadataDto {
        media_id: temp_media_id.clone(),
        file_name: staged.file_name,
        mime_type: staged.mime_type,
        size_bytes: staged.size_bytes,
        width: staged.width.unwrap_or(0),
        height: staged.height.unwrap_or(0),
        has_thumbnail: staged.thumbnail_path.is_some(),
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
        media_id: Some(temp_media_id),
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
