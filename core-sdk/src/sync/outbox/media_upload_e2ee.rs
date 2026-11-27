//! E2EE `CME1` staged media upload & wire payload encryption helpers for [`super::OutboxDispatcher`].

use chat_proto::v1 as proto;
use zeroize::Zeroizing;

use crate::media::{MediaTransferService, UploadStagedE2eeMediaParams, UploadedE2eeMediaResult};
use crate::storage::{MessageRow, OutboxItemRow};
use crate::transport::{CoreErrorCode, TransportError};

use super::dispatcher::OutboxDispatcher;
use super::e2ee_media_meta::{
    E2EE_MEDIA_PAYLOAD_VERSION, E2eeMediaCipherPayload, StagedE2eeMediaKeys,
    build_bound_e2ee_media_metadata, decode_staged_e2ee_media_keys, extract_staged_e2ee_media_keys,
    generate_staged_e2ee_media_keys,
};
use super::media_upload_worker::{PreparedMediaDispatch, StagedCtx};

impl OutboxDispatcher {
    pub(super) async fn prepare_e2ee_staged(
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
            Err(e) if self.is_cancelled_upload_error(item, &e).await? => {
                return Ok(PreparedMediaDispatch::Cancelled);
            }
            Err(e) => return Err(e),
        };
        let payload = build_cipher_payload(&up, &keys, msg, file_name, mime);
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
        let json = Zeroizing::new(serde_json::to_string(payload).map_err(|e| {
            TransportError::new(CoreErrorCode::Internal, format!("serialize: {e}"))
        })?);
        enc.encrypt_for_wire(conv_id, &json)
            .await?
            .ok_or_else(|| TransportError::new(CoreErrorCode::Internal, "e2ee encryptor declined"))
    }
}

fn build_cipher_payload(
    up: &UploadedE2eeMediaResult,
    keys: &StagedE2eeMediaKeys,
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
        file_key_b64: keys.file_key_b64.clone(),
        nonce_prefix_b64: keys.nonce_prefix_b64.clone(),
        plaintext_sha256: up.plaintext_sha256.clone(),
        ciphertext_sha256: up.ciphertext_sha256.clone(),
        thumb_key_b64: has_thumb.then(|| keys.thumb_key_b64.clone()).flatten(),
        thumb_nonce_prefix_b64: has_thumb
            .then(|| keys.thumb_nonce_prefix_b64.clone())
            .flatten(),
        thumb_plaintext_sha256: up.thumb_plaintext_sha256.clone(),
        thumb_ciphertext_sha256: up.thumb_ciphertext_sha256.clone(),
    }
}
