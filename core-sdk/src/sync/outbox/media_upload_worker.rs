//! Offline-First `SEND_MEDIA` background upload worker invoked inside [`OutboxDispatcher::drain_ready`]
//! (`ATT-08`, `BLK-W51-01`, Wave 5.2 `M2`).

use std::path::PathBuf;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use prost::Message as _;
use rusqlite::{OptionalExtension as _, params};

use crate::media::{UploadStagedMediaParams, UploadedMediaResult};
use crate::storage::{OutboxItemRow, safe_remove_sandboxed_file};
use crate::transport::{CoreErrorCode, SdkEvent, TransportError};

use super::dispatcher::OutboxDispatcher;
use super::domain::{
    OutboundMediaMeta, SEND_STATUS_SENDING, SEND_STATUS_SENT, build_outbound_media_metadata,
    is_send_payload_type,
};

const SQL_OUTBOX_ITEM_EXISTS: &str = "SELECT 1 FROM outbox_queue WHERE client_msg_id = ?1";

pub(super) enum PreparedMediaDispatch {
    Ready(Box<proto::WirePayload>),
    Cancelled,
}

struct StagedCleanupPaths {
    cache_dir: PathBuf,
    staged_file_path: PathBuf,
    staged_thumb_path: Option<PathBuf>,
}

impl OutboxDispatcher {
    pub(super) async fn prepare_staged_media_for_ws(
        &self,
        item: &OutboxItemRow,
        payload: proto::WirePayload,
        now_ms: i64,
    ) -> Result<PreparedMediaDispatch, TransportError> {
        let Some(media_svc) = self.media_service.as_ref() else {
            return Err(TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "media transfer service not attached to outbox dispatcher",
            ));
        };
        let Some(wire_payload::Body::SendMessageRequest(mut req)) = payload.body else {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "staged SEND_MEDIA outbox item missing SendMessageRequest",
            ));
        };
        let Some(local_path_str) = item.local_file_path.as_deref() else {
            return Ok(PreparedMediaDispatch::Ready(Box::new(proto::WirePayload {
                body: Some(wire_payload::Body::SendMessageRequest(req)),
            })));
        };

        let upload_params = self
            .build_staged_upload_params(item, PathBuf::from(local_path_str), now_ms)
            .await?;
        let cleanup = StagedCleanupPaths {
            cache_dir: media_svc.cache_dir().to_path_buf(),
            staged_file_path: upload_params.staged_file_path.clone(),
            staged_thumb_path: upload_params.thumbnail_path.clone(),
        };
        let file_name = upload_params.file_name.clone();
        let uploaded = match media_svc.upload_staged_media(upload_params).await {
            Ok(res) => res,
            Err(err) if err.code() == CoreErrorCode::Conflict => {
                if !self.is_outbox_item_present(&item.client_msg_id).await? {
                    return Ok(PreparedMediaDispatch::Cancelled);
                }
                return Err(err);
            }
            Err(err) => return Err(err),
        };
        req.media_id.clone_from(&uploaded.media_id);
        self.bind_completed_media(item, req, &uploaded, file_name, &cleanup)
            .await
    }

    async fn bind_completed_media(
        &self,
        item: &OutboxItemRow,
        req: proto::SendMessageRequest,
        uploaded: &UploadedMediaResult,
        file_name: String,
        cleanup: &StagedCleanupPaths,
    ) -> Result<PreparedMediaDispatch, TransportError> {
        let is_e2ee = self
            .find_message_by_conv_and_client_id(&item.conversation_id, &item.client_msg_id)
            .await?
            .is_some_and(|m| message_metadata_has_e2ee(&m.metadata_json));
        let bound_meta = build_outbound_media_metadata(
            &OutboundMediaMeta {
                media_id: uploaded.media_id.clone(),
                file_name,
                mime_type: uploaded.detected_mime.clone(),
                size_bytes: uploaded.actual_size_bytes,
                width: uploaded.width.unwrap_or(0),
                height: uploaded.height.unwrap_or(0),
                has_thumbnail: uploaded.thumbnail_path.is_some(),
                local_file_path: None,
            },
            is_e2ee,
        );
        let bound = self
            .storage
            .writer()
            .bind_uploaded_media_to_outbox(
                &item.conversation_id,
                &item.client_msg_id,
                &uploaded.media_id,
                &bound_meta,
                req.encode_to_vec(),
            )
            .await?;
        if !bound {
            self.cleanup_late_cancelled_upload(uploaded, cleanup).await;
            return Ok(PreparedMediaDispatch::Cancelled);
        }
        cleanup_post_bind_staged_files(uploaded, cleanup);
        self.emit_event(SdkEvent::MessageUpserted {
            conversation_id: item.conversation_id.clone(),
            client_msg_id: item.client_msg_id.clone(),
            server_msg_id: None,
            seq_id: None,
            send_status: SEND_STATUS_SENDING.to_owned(),
        });
        Ok(PreparedMediaDispatch::Ready(Box::new(proto::WirePayload {
            body: Some(wire_payload::Body::SendMessageRequest(req)),
        })))
    }

    async fn cleanup_late_cancelled_upload(
        &self,
        uploaded: &UploadedMediaResult,
        cleanup: &StagedCleanupPaths,
    ) {
        let _ = safe_remove_sandboxed_file(&cleanup.cache_dir, &uploaded.local_path);
        if let Some(ref thumb) = uploaded.thumbnail_path {
            let _ = safe_remove_sandboxed_file(&cleanup.cache_dir, thumb);
        }
        let _ = safe_remove_sandboxed_file(&cleanup.cache_dir, &cleanup.staged_file_path);
        if let Some(ref st_thumb) = cleanup.staged_thumb_path
            && uploaded.thumbnail_path.as_ref() != Some(st_thumb)
        {
            let _ = safe_remove_sandboxed_file(&cleanup.cache_dir, st_thumb);
        }
        let _ = self
            .storage
            .writer()
            .delete_media_cache_entry(&uploaded.media_id)
            .await;
    }

    async fn build_staged_upload_params(
        &self,
        item: &OutboxItemRow,
        staged_file_path: PathBuf,
        now_ms: i64,
    ) -> Result<UploadStagedMediaParams, TransportError> {
        let cached = self
            .storage
            .reader()
            .get_media_cache_by_id(&item.client_msg_id)
            .await?;
        let default_name = staged_file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("attachment.bin")
            .to_owned();
        let (file_name, media_kind, width, height, thumbnail_path) = match cached {
            Some(row) => (
                row.file_name,
                row.media_kind,
                row.width.and_then(|w| u32::try_from(w).ok()),
                row.height.and_then(|h| u32::try_from(h).ok()),
                row.thumbnail_path.map(PathBuf::from),
            ),
            None => (default_name, "FILE".to_owned(), None, None, None),
        };
        Ok(UploadStagedMediaParams {
            client_msg_id: item.client_msg_id.clone(),
            conversation_id: item.conversation_id.clone(),
            staged_file_path,
            file_name,
            media_kind,
            width,
            height,
            thumbnail_path,
            now_ms,
        })
    }

    async fn is_outbox_item_present(&self, client_msg_id: &str) -> Result<bool, TransportError> {
        let cid = client_msg_id.to_owned();
        let exists = self
            .storage
            .reader()
            .execute(move |conn| {
                let row: Option<i64> = conn
                    .query_row(SQL_OUTBOX_ITEM_EXISTS, params![cid], |r| r.get(0))
                    .optional()?;
                Ok(row.is_some())
            })
            .await?;
        Ok(exists)
    }

    pub(super) async fn sync_failed_message_status(
        &self,
        item: &OutboxItemRow,
        msg_status: &str,
    ) -> Result<(), TransportError> {
        if !is_send_payload_type(&item.payload_type) {
            return Ok(());
        }
        if let Some(msg) = self
            .find_message_by_conv_and_client_id(&item.conversation_id, &item.client_msg_id)
            .await?
        {
            self.update_message_send_status(&msg, msg_status).await?;
            self.emit_event(SdkEvent::MessageUpserted {
                conversation_id: item.conversation_id.clone(),
                client_msg_id: item.client_msg_id.clone(),
                server_msg_id: msg.server_msg_id,
                seq_id: msg.seq_id.and_then(|s| u64::try_from(s).ok()),
                send_status: msg_status.to_owned(),
            });
        }
        Ok(())
    }

    pub(super) async fn apply_send_ack(
        &self,
        item: &OutboxItemRow,
        ack: proto::SendMessageAck,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        let epoch = i64::from(ack.timeline_epoch);
        let seq = i64::try_from(ack.seq_id).unwrap_or(i64::MAX);
        let _ = self
            .storage
            .writer()
            .ack_optimistic_message(
                &ack.conversation_id,
                &ack.client_msg_id,
                &ack.server_msg_id,
                epoch,
                seq,
            )
            .await?;
        let _ = self
            .storage
            .writer()
            .delete_outbox_item(&item.client_msg_id)
            .await?;
        self.emit_event(SdkEvent::MessageUpserted {
            conversation_id: ack.conversation_id.clone(),
            client_msg_id: ack.client_msg_id,
            server_msg_id: Some(ack.server_msg_id),
            seq_id: Some(ack.seq_id),
            send_status: SEND_STATUS_SENT.to_owned(),
        });
        self.update_conversation_on_send_ack(&ack.conversation_id, epoch, seq, now_ms)
            .await
    }

    pub(super) async fn apply_edit_ack(
        &self,
        item: &OutboxItemRow,
        ack: proto::EditMessageAck,
    ) -> Result<(), TransportError> {
        let mut edited = false;
        if let Ok(req) = proto::EditMessageRequest::decode(item.payload_blob.as_slice()) {
            edited = self
                .storage
                .writer()
                .edit_message(
                    &ack.conversation_id,
                    &ack.server_msg_id,
                    Some(req.new_body_text),
                    ack.edited_at_ms,
                    None,
                )
                .await?;
        }
        let _ = self
            .storage
            .writer()
            .delete_outbox_item(&item.client_msg_id)
            .await?;
        if edited {
            self.refresh_conversation_preview_and_emit(&ack.conversation_id)
                .await?;
        }
        Ok(())
    }

    pub(super) async fn apply_revoke_ack(
        &self,
        item: &OutboxItemRow,
        ack: proto::RevokeMessageAck,
    ) -> Result<(), TransportError> {
        let revoked = self
            .storage
            .writer()
            .revoke_message(&ack.conversation_id, &ack.server_msg_id, ack.revoked_at_ms)
            .await?;
        let _ = self
            .storage
            .writer()
            .delete_outbox_item(&item.client_msg_id)
            .await?;
        self.emit_event(SdkEvent::MessageRevoked {
            conversation_id: ack.conversation_id.clone(),
            server_msg_id: ack.server_msg_id,
        });
        if revoked {
            self.refresh_conversation_preview_and_emit(&ack.conversation_id)
                .await?;
        }
        Ok(())
    }
}

fn cleanup_post_bind_staged_files(uploaded: &UploadedMediaResult, cleanup: &StagedCleanupPaths) {
    if cleanup.staged_file_path != uploaded.local_path {
        let _ = safe_remove_sandboxed_file(&cleanup.cache_dir, &cleanup.staged_file_path);
    }
    if let Some(ref st_thumb) = cleanup.staged_thumb_path
        && uploaded.thumbnail_path.as_ref() != Some(st_thumb)
    {
        let _ = safe_remove_sandboxed_file(&cleanup.cache_dir, st_thumb);
    }
}

fn message_metadata_has_e2ee(raw_json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw_json)
        .ok()
        .and_then(|v| v.get("e2ee").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}
