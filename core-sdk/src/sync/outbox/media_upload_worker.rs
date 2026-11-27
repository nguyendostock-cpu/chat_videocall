//! Offline-First `SEND_MEDIA` background upload worker invoked inside [`OutboxDispatcher::drain_ready`]
//! supporting both plaintext and `CME1` E2EE staged attachments (`ATT-08`, Wave 5.2 `M2`, Wave 5.3 `M3`).

use std::path::PathBuf;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use prost::Message as _;
use rusqlite::{OptionalExtension as _, params};

use crate::media::{
    MediaTransferService, UploadStagedE2eeMediaParams, UploadStagedMediaParams,
    UploadedE2eeMediaResult, UploadedMediaResult,
};
use crate::storage::{MessageRow, OutboxItemRow, safe_remove_sandboxed_file};
use crate::transport::{CoreErrorCode, SdkEvent, TransportError};

use super::dispatcher::OutboxDispatcher;
use super::domain::{
    OutboundMediaMeta, SEND_STATUS_SENDING, build_outbound_media_metadata, is_send_payload_type,
};
use super::e2ee_media_meta::{
    E2EE_MEDIA_PAYLOAD_VERSION, E2eeMediaCipherPayload, StagedE2eeMediaKeys,
    build_bound_e2ee_media_metadata, decode_staged_e2ee_media_keys, extract_staged_e2ee_media_keys,
    generate_staged_e2ee_media_keys,
};

const SQL_OUTBOX_ITEM_EXISTS: &str = "SELECT 1 FROM outbox_queue WHERE client_msg_id = ?1";

pub(super) enum PreparedMediaDispatch {
    Ready(Box<proto::WirePayload>),
    Cancelled,
}

struct StagedCleanup {
    cache_dir: PathBuf,
    file: PathBuf,
    thumb: Option<PathBuf>,
}

struct StagedCtx {
    params: UploadStagedMediaParams,
    mime_type: String,
    cleanup: StagedCleanup,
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
                "media service missing",
            ));
        };
        let Some(wire_payload::Body::SendMessageRequest(req)) = payload.body else {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "staged SEND_MEDIA missing req",
            ));
        };
        let Some(local_path) = item.local_file_path.as_deref() else {
            return Ok(PreparedMediaDispatch::Ready(Box::new(proto::WirePayload {
                body: Some(wire_payload::Body::SendMessageRequest(req)),
            })));
        };
        let msg = self
            .find_message_by_conv_and_client_id(&item.conversation_id, &item.client_msg_id)
            .await?;
        let ctx = self
            .build_staged_ctx(
                media_svc,
                item,
                PathBuf::from(local_path),
                msg.as_ref(),
                now_ms,
            )
            .await?;
        let is_e2ee = msg.as_ref().is_some_and(|m| meta_is_e2ee(&m.metadata_json))
            || self.is_conversation_e2ee(&item.conversation_id).await;
        if is_e2ee {
            self.prepare_e2ee_staged(media_svc, item, req, ctx, msg.as_ref())
                .await
        } else {
            self.prepare_plain_staged(media_svc, item, req, ctx).await
        }
    }

    async fn prepare_plain_staged(
        &self,
        media_svc: &MediaTransferService,
        item: &OutboxItemRow,
        mut req: proto::SendMessageRequest,
        ctx: StagedCtx,
    ) -> Result<PreparedMediaDispatch, TransportError> {
        let file_name = ctx.params.file_name.clone();
        let uploaded = match media_svc.upload_staged_media(ctx.params).await {
            Ok(res) => res,
            Err(e) if self.is_cancelled_conflict(item, &e).await? => {
                return Ok(PreparedMediaDispatch::Cancelled);
            }
            Err(e) => return Err(e),
        };
        req.media_id.clone_from(&uploaded.media_id);
        let meta = build_outbound_media_metadata(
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
            false,
        );
        self.commit_bound(item, req, &uploaded, &meta, &ctx.cleanup)
            .await
    }

    async fn prepare_e2ee_staged(
        &self,
        media_svc: &MediaTransferService,
        item: &OutboxItemRow,
        mut req: proto::SendMessageRequest,
        ctx: StagedCtx,
        msg: Option<&MessageRow>,
    ) -> Result<PreparedMediaDispatch, TransportError> {
        let keys = match msg.and_then(|m| extract_staged_e2ee_media_keys(&m.metadata_json)) {
            Some(k) => k,
            None => generate_staged_e2ee_media_keys(ctx.params.thumbnail_path.is_some())?,
        };
        let dec = decode_staged_e2ee_media_keys(&keys)?;
        let (file_name, mime) = (ctx.params.file_name.clone(), ctx.mime_type);
        let up = match media_svc
            .upload_staged_e2ee_media(UploadStagedE2eeMediaParams {
                client_msg_id: ctx.params.client_msg_id,
                conversation_id: ctx.params.conversation_id,
                staged_file_path: ctx.params.staged_file_path,
                file_name: file_name.clone(),
                media_kind: ctx.params.media_kind,
                mime_type: mime.clone(),
                width: ctx.params.width,
                height: ctx.params.height,
                thumbnail_path: ctx.params.thumbnail_path,
                file_key: dec.file_key,
                nonce_prefix: dec.nonce_prefix,
                thumb_key: dec.thumb_key,
                thumb_nonce_prefix: dec.thumb_nonce_prefix,
                now_ms: ctx.params.now_ms,
            })
            .await
        {
            Ok(res) => res,
            Err(e) if self.is_cancelled_conflict(item, &e).await? => {
                return Ok(PreparedMediaDispatch::Cancelled);
            }
            Err(e) => return Err(e),
        };
        let payload = build_cipher_payload(&up, keys, msg, file_name, mime);
        req.e2ee_ciphertext = self
            .encrypt_media_payload(&item.conversation_id, &payload)
            .await?;
        req.body_text.clear();
        req.media_id.clone_from(&up.uploaded.media_id);
        let meta = build_bound_e2ee_media_metadata(
            msg.map(|m| m.metadata_json.as_str()),
            Some(&up.uploaded.media_id),
            &payload,
        );
        self.commit_bound(item, req, &up.uploaded, &meta, &ctx.cleanup)
            .await
    }

    async fn encrypt_media_payload(
        &self,
        conv_id: &str,
        payload: &E2eeMediaCipherPayload,
    ) -> Result<Vec<u8>, TransportError> {
        let Some(ref enc) = self.e2ee_encryptor else {
            return Err(TransportError::new(
                CoreErrorCode::Internal,
                "e2ee encryptor missing",
            ));
        };
        let json = serde_json::to_string(payload)
            .map_err(|e| TransportError::new(CoreErrorCode::Internal, format!("serialize: {e}")))?;
        enc.encrypt_for_wire(conv_id, &json)
            .await?
            .ok_or_else(|| TransportError::new(CoreErrorCode::Internal, "e2ee encryptor declined"))
    }

    async fn is_cancelled_conflict(
        &self,
        item: &OutboxItemRow,
        err: &TransportError,
    ) -> Result<bool, TransportError> {
        if err.code() != CoreErrorCode::Conflict {
            return Ok(false);
        }
        let cid = item.client_msg_id.clone();
        let present = self
            .storage
            .reader()
            .execute(move |conn| {
                Ok(conn
                    .query_row(SQL_OUTBOX_ITEM_EXISTS, params![cid], |r| r.get::<_, i64>(0))
                    .optional()?
                    .is_some())
            })
            .await?;
        Ok(!present)
    }

    async fn commit_bound(
        &self,
        item: &OutboxItemRow,
        req: proto::SendMessageRequest,
        uploaded: &UploadedMediaResult,
        bound_meta: &str,
        cleanup: &StagedCleanup,
    ) -> Result<PreparedMediaDispatch, TransportError> {
        let bound = self
            .storage
            .writer()
            .bind_uploaded_media_to_outbox(
                &item.conversation_id,
                &item.client_msg_id,
                &uploaded.media_id,
                bound_meta,
                req.encode_to_vec(),
            )
            .await?;
        if !bound {
            cleanup_paths(uploaded, cleanup, true);
            let _ = self
                .storage
                .writer()
                .delete_media_cache_entry(&uploaded.media_id)
                .await;
            return Ok(PreparedMediaDispatch::Cancelled);
        }
        cleanup_paths(uploaded, cleanup, false);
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

    async fn build_staged_ctx(
        &self,
        media_svc: &MediaTransferService,
        item: &OutboxItemRow,
        staged_file_path: PathBuf,
        msg: Option<&MessageRow>,
        now_ms: i64,
    ) -> Result<StagedCtx, TransportError> {
        let cached = self
            .storage
            .reader()
            .get_media_cache_by_id(&item.client_msg_id)
            .await?;
        let def_name = staged_file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("attachment.bin")
            .to_owned();
        let def_mime = msg
            .and_then(|m| extract_mime(&m.metadata_json))
            .unwrap_or_else(|| "application/octet-stream".to_owned());
        let (file_name, media_kind, mime_type, width, height, thumbnail_path) = match cached {
            Some(r) => (
                r.file_name,
                r.media_kind,
                r.mime_type,
                r.width.and_then(|w| u32::try_from(w).ok()),
                r.height.and_then(|h| u32::try_from(h).ok()),
                r.thumbnail_path.map(PathBuf::from),
            ),
            None => (def_name, "FILE".to_owned(), def_mime, None, None, None),
        };
        let cleanup = StagedCleanup {
            cache_dir: media_svc.cache_dir().to_path_buf(),
            file: staged_file_path.clone(),
            thumb: thumbnail_path.clone(),
        };
        Ok(StagedCtx {
            params: UploadStagedMediaParams {
                client_msg_id: item.client_msg_id.clone(),
                conversation_id: item.conversation_id.clone(),
                staged_file_path,
                file_name,
                media_kind,
                width,
                height,
                thumbnail_path,
                now_ms,
            },
            mime_type,
            cleanup,
        })
    }

    pub(super) async fn sync_failed_message_status(
        &self,
        item: &OutboxItemRow,
        status: &str,
    ) -> Result<(), TransportError> {
        if !is_send_payload_type(&item.payload_type) {
            return Ok(());
        }
        if let Some(msg) = self
            .find_message_by_conv_and_client_id(&item.conversation_id, &item.client_msg_id)
            .await?
        {
            self.update_message_send_status(&msg, status).await?;
            self.emit_event(SdkEvent::MessageUpserted {
                conversation_id: item.conversation_id.clone(),
                client_msg_id: item.client_msg_id.clone(),
                server_msg_id: msg.server_msg_id,
                seq_id: msg.seq_id.and_then(|s| u64::try_from(s).ok()),
                send_status: status.to_owned(),
            });
        }
        Ok(())
    }
}

fn build_cipher_payload(
    up: &UploadedE2eeMediaResult,
    keys: StagedE2eeMediaKeys,
    msg: Option<&MessageRow>,
    file_name: String,
    mime_type: String,
) -> E2eeMediaCipherPayload {
    let has_thumb = up.thumb_ciphertext_sha256.is_some();
    E2eeMediaCipherPayload {
        v: E2EE_MEDIA_PAYLOAD_VERSION,
        caption: msg.and_then(|m| m.body_text.clone()).unwrap_or_default(),
        file_name,
        mime_type,
        plaintext_size_bytes: up.plaintext_size_bytes,
        width: up.uploaded.width,
        height: up.uploaded.height,
        has_thumbnail: has_thumb,
        file_key_b64: keys.file_key_b64,
        nonce_prefix_b64: keys.nonce_prefix_b64,
        plaintext_sha256: up.plaintext_sha256.clone(),
        ciphertext_sha256: up.ciphertext_sha256.clone(),
        thumb_key_b64: has_thumb.then_some(keys.thumb_key_b64).flatten(),
        thumb_nonce_prefix_b64: has_thumb.then_some(keys.thumb_nonce_prefix_b64).flatten(),
        thumb_plaintext_sha256: up.thumb_plaintext_sha256.clone(),
        thumb_ciphertext_sha256: up.thumb_ciphertext_sha256.clone(),
    }
}

fn cleanup_paths(up: &UploadedMediaResult, c: &StagedCleanup, remove_uploaded: bool) {
    if remove_uploaded {
        let _ = safe_remove_sandboxed_file(&c.cache_dir, &up.local_path);
        if let Some(ref t) = up.thumbnail_path {
            let _ = safe_remove_sandboxed_file(&c.cache_dir, t);
        }
    }
    if remove_uploaded || c.file != up.local_path {
        let _ = safe_remove_sandboxed_file(&c.cache_dir, &c.file);
    }
    if let Some(ref st_t) = c.thumb
        && up.thumbnail_path.as_ref() != Some(st_t)
    {
        let _ = safe_remove_sandboxed_file(&c.cache_dir, st_t);
    }
}

fn meta_is_e2ee(raw: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|v| v.get("e2ee")?.as_bool())
        .unwrap_or(false)
}

fn extract_mime(raw: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()?
        .get("media")?
        .get("mime_type")?
        .as_str()
        .map(ToOwned::to_owned)
}
