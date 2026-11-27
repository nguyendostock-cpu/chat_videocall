//! Stage 3 Round 1 remediation tests for `watermark_sync/` and `SQL_UPSERT_MESSAGE_BATCH`:
//! - Preserve local E2EE keys & decrypted plaintext across stub/desync upserts (`BLK-W53-01`)
//! - Run `statuses` before `apply_offline_edits` and avoid decrypting stale/duplicate edits
//! - Fail-closed plaintext rejection for `TEXT` & `MEDIA` in E2EE rooms (`SEC-W53-H01`).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chat_proto::v1 as proto;
use tokio::sync::mpsc;

use crate::storage::NewMessageRecord;
use crate::sync::outbox::e2ee_media_meta::{
    E2EE_MEDIA_PAYLOAD_VERSION, E2eeMediaCipherPayload, build_bound_e2ee_media_metadata,
    extract_local_e2ee_media_payload,
};
use crate::transport::SdkEvent;

use super::super::{InboundDecryptResult, InboundE2eeDecryptor, WatermarkSyncEngine};
use super::fixtures::{MockSyncTransport, make_proto_msg, seed_conv, setup_storage};

#[derive(Debug)]
struct CountingE2eeDecryptor {
    e2ee_conv: String,
    calls: Arc<AtomicUsize>,
    desync_marked: Arc<Mutex<Vec<(String, String)>>>,
}

#[async_trait]
impl InboundE2eeDecryptor for CountingE2eeDecryptor {
    async fn is_conversation_e2ee_enabled(&self, conversation_id: &str) -> bool {
        conversation_id == self.e2ee_conv
    }

    async fn decrypt_incoming(&self, item: &proto::MessageItem) -> InboundDecryptResult {
        self.calls.fetch_add(1, Ordering::SeqCst);
        InboundDecryptResult::Plaintext(
            String::from_utf8(item.e2ee_ciphertext.clone()).unwrap_or_default(),
        )
    }

    fn mark_desync(&self, conversation_id: &str, msg_id: &str) {
        self.desync_marked
            .lock()
            .expect("lock")
            .push((conversation_id.to_owned(), msg_id.to_owned()));
    }
}

fn sample_media_payload(caption: &str) -> E2eeMediaCipherPayload {
    E2eeMediaCipherPayload {
        v: E2EE_MEDIA_PAYLOAD_VERSION,
        caption: caption.to_owned(),
        file_name: "vault.png".to_owned(),
        mime_type: "image/png".to_owned(),
        plaintext_size_bytes: 2048,
        width: Some(800),
        height: Some(600),
        has_thumbnail: true,
        file_key_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_owned(),
        nonce_prefix_b64: "AAAAAAAAAAA=".to_owned(),
        plaintext_sha256: "a".repeat(64),
        ciphertext_sha256: "b".repeat(64),
        thumb_key_b64: Some("BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=".to_owned()),
        thumb_nonce_prefix_b64: Some("BBBBBBBBBBB=".to_owned()),
        thumb_plaintext_sha256: Some("c".repeat(64)),
        thumb_ciphertext_sha256: Some("d".repeat(64)),
    }
}

fn make_e2ee_media_record(conv_id: &str, caption: &str) -> NewMessageRecord {
    let payload = sample_media_payload(caption);
    let bound_meta = build_bound_e2ee_media_metadata(None, Some("m-secret-1"), &payload);
    NewMessageRecord {
        server_msg_id: Some("srv-m1".to_owned()),
        client_msg_id: "cli-m1".to_owned(),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: 1,
        seq_id: Some(1),
        seq_sub_order: 0,
        sender_id: "u1".to_owned(),
        msg_type: "MEDIA".to_owned(),
        body_text: Some(caption.to_owned()),
        media_id: Some("m-secret-1".to_owned()),
        reply_to_msg_id: None,
        metadata_json: bound_meta,
        send_status: "SENT".to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms: 1_000,
    }
}

#[tokio::test]
async fn sql_upsert_preserves_e2ee_keys_and_plaintext_against_stub_or_desync_but_allows_revoke() {
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-sql-guard", 1, 1).await;
    let orig_media = make_e2ee_media_record("room-sql-guard", "Ảnh mật");
    storage
        .writer()
        .upsert_messages_batch(vec![orig_media.clone()])
        .await
        .expect("insert");

    let mut stub = orig_media.clone();
    stub.body_text = None;
    stub.media_id = None;
    stub.metadata_json = r#"{"e2ee":true,"media":{"media_id":"m-secret-1","file_name":"encrypted.bin","mime_type":"application/octet-stream","size_bytes":2100,"width":0,"height":0,"has_thumbnail":true}}"#.to_owned();
    let mut desync = orig_media.clone();
    desync.body_text = None;
    desync.media_id = None;
    desync.metadata_json = r#"{"e2ee":true,"e2ee_desync":true}"#.to_owned();
    storage
        .writer()
        .upsert_messages_batch(vec![stub, desync])
        .await
        .expect("upsert stub & desync");

    let preserved = storage
        .reader()
        .get_message_by_client_id("room-sql-guard", "cli-m1")
        .await
        .expect("q")
        .expect("row");
    assert_eq!(preserved.body_text.as_deref(), Some("Ảnh mật"));
    assert_eq!(preserved.media_id.as_deref(), Some("m-secret-1"));
    assert!(extract_local_e2ee_media_payload(&preserved.metadata_json).is_some());

    let mut revoked = orig_media;
    revoked.body_text = None;
    revoked.media_id = None;
    revoked.revoked_at_ms = Some(9_999);
    revoked.metadata_json = r#"{"e2ee":true}"#.to_owned();
    storage
        .writer()
        .upsert_messages_batch(vec![revoked])
        .await
        .expect("revoke");

    let after_revoke = storage
        .reader()
        .get_message_by_client_id("room-sql-guard", "cli-m1")
        .await
        .expect("q")
        .expect("row");
    assert_eq!(
        (
            after_revoke.body_text,
            after_revoke.media_id,
            after_revoke.revoked_at_ms
        ),
        (None, None, Some(9_999))
    );
}

fn build_combined_delta_and_edit_response(
    initial: proto::MessageItem,
    edited: proto::MessageItem,
) -> proto::SyncWatermarksResponse {
    proto::SyncWatermarksResponse {
        statuses: vec![proto::RoomSyncStatus {
            conversation_id: "room-order".to_owned(),
            directive: proto::SyncDirective::DeltaAvailable as i32,
            server_epoch: 1,
            server_head_seq: 1,
            min_retained_seq: 1,
            last_read_seq_id: 0,
            unread_count: 1,
            inline_messages: vec![initial],
            has_more_delta: false,
        }],
        edited_messages: vec![edited],
        server_edit_cursor_ms: 5_000,
        ..proto::SyncWatermarksResponse::default()
    }
}

#[tokio::test]
async fn apply_sync_runs_statuses_before_offline_edits_and_skips_duplicate_ratchet_decrypts() {
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-order", 1, 0).await;
    let calls = Arc::new(AtomicUsize::new(0));
    let decryptor = Arc::new(CountingE2eeDecryptor {
        e2ee_conv: "room-order".to_owned(),
        calls: Arc::clone(&calls),
        desync_marked: Arc::new(Mutex::new(Vec::new())),
    });
    let engine = WatermarkSyncEngine::new(storage.clone(), None).with_e2ee_decryptor(decryptor);
    let transport = Arc::new(MockSyncTransport::default());

    let mut initial = make_proto_msg("room-order", 1, 1, "");
    initial.e2ee_ciphertext = b"v1 plaintext".to_vec();
    let mut edited = initial.clone();
    edited.e2ee_ciphertext = b"v2 edited plaintext".to_vec();
    edited.edited_at_ms = 5_000;

    transport.set_sync_response(build_combined_delta_and_edit_response(
        initial.clone(),
        edited.clone(),
    ));
    let summary = engine
        .sync_all(transport.as_ref(), 6_000)
        .await
        .expect("sync");
    assert_eq!((summary.messages_persisted, summary.edited_applied), (1, 1));
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    let row = storage
        .reader()
        .get_message_by_server_id("room-order", &initial.server_msg_id)
        .await
        .expect("q")
        .expect("row");
    assert_eq!(row.body_text.as_deref(), Some("v2 edited plaintext"));
    let conv = storage
        .reader()
        .get_conversation("room-order")
        .await
        .expect("c")
        .expect("row");
    assert_eq!(
        conv.last_message_preview.as_deref(),
        Some("v2 edited plaintext")
    );

    let _ = engine
        .apply_live_message(&edited, 6_500)
        .await
        .expect("live dup");
    transport.set_sync_response(proto::SyncWatermarksResponse {
        edited_messages: vec![edited],
        server_edit_cursor_ms: 5_000,
        ..proto::SyncWatermarksResponse::default()
    });
    let summary2 = engine
        .sync_all(transport.as_ref(), 7_000)
        .await
        .expect("sync2");
    assert_eq!(summary2.edited_applied, 0);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn e2ee_room_fails_closed_on_plaintext_text_and_media_items() {
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-e2ee-strict", 1, 0).await;
    let desync_marked = Arc::new(Mutex::new(Vec::new()));
    let decryptor = Arc::new(CountingE2eeDecryptor {
        e2ee_conv: "room-e2ee-strict".to_owned(),
        calls: Arc::new(AtomicUsize::new(0)),
        desync_marked: Arc::clone(&desync_marked),
    });
    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let engine =
        WatermarkSyncEngine::new(storage.clone(), Some(ev_tx)).with_e2ee_decryptor(decryptor);

    let plain_text = make_proto_msg("room-e2ee-strict", 1, 1, "spoofed plaintext");
    let mut plain_media = make_proto_msg("room-e2ee-strict", 1, 2, "spoofed caption");
    plain_media.msg_type = proto::MessageType::Media as i32;
    plain_media.media = Some(proto::MediaMetadata {
        media_id: "m-unencrypted".to_owned(),
        file_name: "leak.png".to_owned(),
        mime_type: "image/png".to_owned(),
        size_bytes: 100,
        ..proto::MediaMetadata::default()
    });

    let _ = engine
        .apply_live_message(&plain_text, 10_000)
        .await
        .expect("text");
    let _ = engine
        .apply_live_message(&plain_media, 10_100)
        .await
        .expect("media");

    let t_row = storage
        .reader()
        .get_message_by_server_id("room-e2ee-strict", &plain_text.server_msg_id)
        .await
        .expect("q")
        .expect("t");
    let m_row = storage
        .reader()
        .get_message_by_server_id("room-e2ee-strict", &plain_media.server_msg_id)
        .await
        .expect("q")
        .expect("m");
    assert_eq!(t_row.body_text, None);
    assert!(t_row.metadata_json.contains("\"e2ee_desync\":true"));
    assert_eq!((m_row.body_text, m_row.media_id), (None, None));
    assert!(m_row.metadata_json.contains("\"e2ee_desync\":true"));

    let mut desync_events = 0_usize;
    while let Ok(ev) = ev_rx.try_recv() {
        if matches!(
            ev,
            SdkEvent::MessageUpserted { ref send_status, .. } if send_status == "E2EE_DESYNC"
        ) {
            desync_events += 1;
        }
    }
    assert_eq!(desync_events, 2);
    assert_eq!(desync_marked.lock().expect("lock").len(), 2);
}
