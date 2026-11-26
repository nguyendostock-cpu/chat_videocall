//! Preview integration tests for [`WatermarkSyncEngine`]: live `CALL_EVENT` (preserving raw
//! `messages.body_text`), live edit/revoke preview refresh (`RC-04`), offline E2EE edit decryption
//! and out-of-statuses tombstone refresh (`HRK-W51-02`).

use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use chat_proto::v1 as proto;
use tokio::sync::mpsc;

use crate::storage::LocalStorage;
use crate::transport::SdkEvent;

use super::super::{InboundDecryptResult, InboundE2eeDecryptor, WatermarkSyncEngine};
use super::fixtures::{
    MockSyncTransport, make_proto_msg, seed_conv, seed_text_record, setup_storage,
};

#[derive(Debug)]
struct StaticDecryptor(String);

#[async_trait]
impl InboundE2eeDecryptor for StaticDecryptor {
    async fn decrypt_incoming(&self, _item: &proto::MessageItem) -> InboundDecryptResult {
        InboundDecryptResult::Plaintext(self.0.clone())
    }
}

#[derive(Debug)]
struct DesyncDecryptor;

#[async_trait]
impl InboundE2eeDecryptor for DesyncDecryptor {
    async fn decrypt_incoming(&self, _item: &proto::MessageItem) -> InboundDecryptResult {
        InboundDecryptResult::Desync {
            reason: "missing sender key".to_owned(),
        }
    }
}

async fn read_preview(storage: &LocalStorage, conv_id: &str) -> Option<String> {
    storage
        .reader()
        .get_conversation(conv_id)
        .await
        .expect("read")
        .expect("row")
        .last_message_preview
}

fn drain_upserted_ids(ev_rx: &mut mpsc::Receiver<SdkEvent>) -> Vec<String> {
    let mut ids = Vec::new();
    while let Ok(ev) = ev_rx.try_recv() {
        if let SdkEvent::ConversationUpserted { conversation_id } = ev {
            ids.push(conversation_id);
        }
    }
    ids
}

#[tokio::test]
async fn live_call_event_encodes_typed_preview_while_preserving_raw_body_json() {
    let (_dir, storage) = setup_storage();
    let current_user = Arc::new(RwLock::new(Some("u-me".to_owned())));
    let engine = WatermarkSyncEngine::new(storage.clone(), None).with_current_user_id(current_user);

    let raw_json = r#"{"call_id":"01a21557-d7ec-7481-9b69-afb907b25a94","duration_secs":125,"ended_at_ms":20000,"media_kind":"video","outcome":"completed","started_at_ms":10000}"#;
    let mut call_msg = make_proto_msg("dm-call", 1, 1, raw_json);
    call_msg.sender_id = "u-peer".to_owned();
    call_msg.msg_type = proto::MessageType::CallEvent as i32;

    let _ = engine
        .apply_live_message(&call_msg, 20_000)
        .await
        .expect("live call");
    let stored = storage
        .reader()
        .get_message_by_server_id("dm-call", &call_msg.server_msg_id)
        .await
        .expect("msg")
        .expect("present");

    assert_eq!(
        read_preview(&storage, "dm-call").await.as_deref(),
        Some("\u{001F}p1|call|video|completed|in|125")
    );
    assert_eq!(stored.body_text.as_deref(), Some(raw_json));
}

#[tokio::test]
async fn live_edit_and_revoke_refresh_conversation_preview_and_emit_upserted() {
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-live-mut", 1, 1).await;
    let _ = storage
        .writer()
        .insert_message(seed_text_record(
            "room-live-mut",
            "srv-1",
            "cli-1",
            1,
            1,
            "original secret",
            5_000,
        ))
        .await
        .expect("seed");
    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx));

    assert!(
        engine
            .apply_live_edited_event(&proto::MessageEditedEvent {
                conversation_id: "room-live-mut".to_owned(),
                server_msg_id: "srv-1".to_owned(),
                new_body_text: "edited clean".to_owned(),
                edited_at_ms: 6_000,
            })
            .await
            .expect("edit")
    );
    assert_eq!(
        read_preview(&storage, "room-live-mut").await.as_deref(),
        Some("edited clean")
    );

    assert!(
        engine
            .apply_live_revoked_event(&proto::MessageRevokedEvent {
                tombstone: Some(proto::RevocationTombstone {
                    conversation_id: "room-live-mut".to_owned(),
                    server_msg_id: "srv-1".to_owned(),
                    timeline_epoch: 1,
                    seq_id: 1,
                    revoked_by: "u1".to_owned(),
                    revoked_at_ms: 7_000,
                    tombstone_id: 10,
                }),
            })
            .await
            .expect("revoke")
    );
    assert_eq!(
        read_preview(&storage, "room-live-mut").await.as_deref(),
        Some("\u{001F}p1|revoked")
    );
    let upserts = drain_upserted_ids(&mut ev_rx);
    assert_eq!(
        upserts
            .iter()
            .filter(|id| id.as_str() == "room-live-mut")
            .count(),
        2
    );
}

fn build_offline_e2ee_and_tombstone_response() -> proto::SyncWatermarksResponse {
    proto::SyncWatermarksResponse {
        statuses: vec![],
        tombstones: vec![proto::RevocationTombstone {
            conversation_id: "room-tomb-only".to_owned(),
            server_msg_id: "srv-tomb-1".to_owned(),
            timeline_epoch: 1,
            seq_id: 1,
            revoked_by: "u1".to_owned(),
            revoked_at_ms: 8_000,
            tombstone_id: 99,
        }],
        server_tombstone_id: 99,
        edited_messages: vec![proto::MessageItem {
            server_msg_id: "srv-e2ee-1".to_owned(),
            client_msg_id: "cli-e2ee-1".to_owned(),
            conversation_id: "room-e2ee-edit".to_owned(),
            timeline_epoch: 1,
            seq_id: 1,
            sender_id: "u1".to_owned(),
            msg_type: proto::MessageType::Text as i32,
            body_text: String::new(),
            e2ee_ciphertext: vec![1, 2, 3, 4],
            edited_at_ms: 8_500,
            ..proto::MessageItem::default()
        }],
        server_edit_cursor_ms: 8_500,
        ..proto::SyncWatermarksResponse::default()
    }
}

#[tokio::test]
async fn offline_e2ee_edit_and_tombstone_outside_statuses_refresh_preview() {
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-e2ee-edit", 1, 1).await;
    seed_conv(&storage, "room-tomb-only", 1, 1).await;
    for (cid, srv, cli, body) in [
        (
            "room-e2ee-edit",
            "srv-e2ee-1",
            "cli-e2ee-1",
            "old cipher plain",
        ),
        (
            "room-tomb-only",
            "srv-tomb-1",
            "cli-tomb-1",
            "sensitive text",
        ),
    ] {
        let _ = storage
            .writer()
            .insert_message(seed_text_record(cid, srv, cli, 1, 1, body, 2_000))
            .await
            .expect("seed");
    }

    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx)).with_e2ee_decryptor(
        Arc::new(StaticDecryptor("decrypted offline edit".to_owned())),
    );
    let transport = Arc::new(MockSyncTransport::default());
    transport.set_sync_response(build_offline_e2ee_and_tombstone_response());

    let summary = engine
        .sync_all(transport.as_ref(), 9_000)
        .await
        .expect("sync");
    assert_eq!((summary.edited_applied, summary.tombstones_applied), (1, 1));
    assert_eq!(
        read_preview(&storage, "room-e2ee-edit").await.as_deref(),
        Some("decrypted offline edit")
    );
    assert_eq!(
        read_preview(&storage, "room-tomb-only").await.as_deref(),
        Some("\u{001F}p1|revoked")
    );
    let upserted = drain_upserted_ids(&mut ev_rx);
    assert!(upserted.contains(&"room-e2ee-edit".to_owned()));
    assert!(upserted.contains(&"room-tomb-only".to_owned()));
}

fn build_single_e2ee_edit_response(
    cid: &str,
    srv: &str,
    cli: &str,
    edited_at_ms: i64,
) -> proto::SyncWatermarksResponse {
    proto::SyncWatermarksResponse {
        edited_messages: vec![proto::MessageItem {
            server_msg_id: srv.to_owned(),
            client_msg_id: cli.to_owned(),
            conversation_id: cid.to_owned(),
            timeline_epoch: 1,
            seq_id: 1,
            sender_id: "u1".to_owned(),
            msg_type: proto::MessageType::Text as i32,
            body_text: String::new(),
            e2ee_ciphertext: vec![9, 8, 7],
            edited_at_ms,
            ..proto::MessageItem::default()
        }],
        server_edit_cursor_ms: edited_at_ms,
        ..proto::SyncWatermarksResponse::default()
    }
}

async fn seed_e2ee_plain_message(
    storage: &LocalStorage,
    cid: &str,
    srv: &str,
    cli: &str,
    body: &str,
) {
    seed_conv(storage, cid, 1, 1).await;
    let mut rec = seed_text_record(cid, srv, cli, 1, 1, body, 2_000);
    rec.metadata_json = r#"{"e2ee":true}"#.to_owned();
    let _ = storage.writer().insert_message(rec).await.expect("seed");
    let _ = storage
        .writer()
        .refresh_conversation_preview(cid, None)
        .await
        .expect("seed preview");
}

#[tokio::test]
async fn offline_e2ee_edit_desync_clears_stale_body_fts_and_marks_desync_preview() {
    let (_dir, storage) = setup_storage();
    seed_e2ee_plain_message(
        &storage,
        "room-desync-edit",
        "srv-d1",
        "cli-d1",
        "confidential old secret",
    )
    .await;
    let pre_hits = storage
        .reader()
        .search_messages_fts("confidential", Some("room-desync-edit".to_owned()), 10, 0)
        .await
        .expect("fts pre");
    assert_eq!(pre_hits.len(), 1);

    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx))
        .with_e2ee_decryptor(Arc::new(DesyncDecryptor));
    let transport = Arc::new(MockSyncTransport::default());
    transport.set_sync_response(build_single_e2ee_edit_response(
        "room-desync-edit",
        "srv-d1",
        "cli-d1",
        8_500,
    ));
    let summary = engine
        .sync_all(transport.as_ref(), 9_000)
        .await
        .expect("sync");
    assert_eq!(summary.edited_applied, 1);

    let stored = storage
        .reader()
        .get_message_by_server_id("room-desync-edit", "srv-d1")
        .await
        .expect("get")
        .expect("row");
    assert_eq!(stored.body_text, None);
    let meta: serde_json::Value = serde_json::from_str(&stored.metadata_json).expect("json");
    assert_eq!(meta["e2ee"].as_bool(), Some(true));
    assert_eq!(meta["e2ee_desync"].as_bool(), Some(true));
    let post_hits = storage
        .reader()
        .search_messages_fts("confidential", Some("room-desync-edit".to_owned()), 10, 0)
        .await
        .expect("fts post");
    assert!(post_hits.is_empty());
    assert_eq!(
        read_preview(&storage, "room-desync-edit").await.as_deref(),
        Some("\u{001F}p1|e2ee|desync")
    );
    assert!(drain_upserted_ids(&mut ev_rx).contains(&"room-desync-edit".to_owned()));
}

#[tokio::test]
async fn sql_edit_message_rejects_older_edited_at_ms_timestamp() {
    let (_dir, storage) = setup_storage();
    seed_conv(&storage, "room-edit-guard", 1, 1).await;
    let _ = storage
        .writer()
        .insert_message(seed_text_record(
            "room-edit-guard",
            "srv-g1",
            "cli-g1",
            1,
            1,
            "v1",
            1_000,
        ))
        .await
        .expect("seed");
    assert!(
        storage
            .writer()
            .edit_message(
                "room-edit-guard",
                "srv-g1",
                Some("v2".to_owned()),
                8_500,
                None
            )
            .await
            .expect("v2")
    );
    assert!(
        !storage
            .writer()
            .edit_message(
                "room-edit-guard",
                "srv-g1",
                Some("stale".to_owned()),
                8_000,
                None
            )
            .await
            .expect("stale")
    );
    let row = storage
        .reader()
        .get_message_by_server_id("room-edit-guard", "srv-g1")
        .await
        .expect("get")
        .expect("row");
    assert_eq!(row.body_text.as_deref(), Some("v2"));
}

async fn seed_desync_message(storage: &LocalStorage, cid: &str, srv: &str, cli: &str) {
    seed_conv(storage, cid, 1, 1).await;
    let mut rec = seed_text_record(cid, srv, cli, 1, 1, "", 2_000);
    rec.body_text = None;
    rec.metadata_json = r#"{"e2ee":true,"e2ee_desync":true}"#.to_owned();
    let _ = storage.writer().insert_message(rec).await.expect("seed");
    let preview = storage
        .writer()
        .refresh_conversation_preview(cid, None)
        .await
        .expect("seed preview");
    assert_eq!(preview.as_deref(), Some("\u{001F}p1|e2ee|desync"));
}

#[tokio::test]
async fn e2ee_desync_recovery_via_offline_edit_clears_desync_flag() {
    let (_dir, storage) = setup_storage();
    seed_desync_message(&storage, "room-rec-edit", "srv-re1", "cli-re1").await;

    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx))
        .with_e2ee_decryptor(Arc::new(StaticDecryptor("recovered plaintext".to_owned())));
    let transport = Arc::new(MockSyncTransport::default());
    transport.set_sync_response(proto::SyncWatermarksResponse {
        edited_messages: vec![proto::MessageItem {
            server_msg_id: "srv-re1".to_owned(),
            client_msg_id: "cli-re1".to_owned(),
            conversation_id: "room-rec-edit".to_owned(),
            timeline_epoch: 1,
            seq_id: 1,
            sender_id: "u1".to_owned(),
            msg_type: proto::MessageType::Text as i32,
            body_text: String::new(),
            e2ee_ciphertext: vec![4, 5, 6],
            edited_at_ms: 9_100,
            ..proto::MessageItem::default()
        }],
        server_edit_cursor_ms: 9_100,
        ..proto::SyncWatermarksResponse::default()
    });
    let summary = engine
        .sync_all(transport.as_ref(), 9_200)
        .await
        .expect("sync");
    assert_eq!(summary.edited_applied, 1);

    let row_edit = storage
        .reader()
        .get_message_by_server_id("room-rec-edit", "srv-re1")
        .await
        .expect("get")
        .expect("row");
    assert_eq!(row_edit.body_text.as_deref(), Some("recovered plaintext"));
    let meta_edit: serde_json::Value = serde_json::from_str(&row_edit.metadata_json).expect("json");
    assert_eq!(
        meta_edit.get("e2ee").and_then(serde_json::Value::as_bool),
        Some(true)
    );
    assert_eq!(meta_edit.get("e2ee_desync"), None);
    assert_eq!(
        read_preview(&storage, "room-rec-edit").await.as_deref(),
        Some("recovered plaintext")
    );
    assert!(drain_upserted_ids(&mut ev_rx).contains(&"room-rec-edit".to_owned()));
}

#[tokio::test]
async fn e2ee_desync_recovery_via_batch_upsert_updates_metadata_and_preview() {
    let (_dir, storage) = setup_storage();
    seed_desync_message(&storage, "room-rec-batch", "srv-rb1", "cli-rb1").await;

    let engine = WatermarkSyncEngine::new(storage.clone(), None)
        .with_e2ee_decryptor(Arc::new(StaticDecryptor("recovered plaintext".to_owned())));
    let mut redelivered = make_proto_msg("room-rec-batch", 1, 1, "");
    redelivered.server_msg_id = "srv-rb1".to_owned();
    redelivered.client_msg_id = "cli-rb1".to_owned();
    redelivered.e2ee_ciphertext = vec![1, 1, 1];
    let _ = engine
        .apply_live_message(&redelivered, 9_500)
        .await
        .expect("live recover");

    let row_batch = storage
        .reader()
        .get_message_by_server_id("room-rec-batch", "srv-rb1")
        .await
        .expect("get")
        .expect("row");
    assert_eq!(row_batch.body_text.as_deref(), Some("recovered plaintext"));
    let meta_batch: serde_json::Value =
        serde_json::from_str(&row_batch.metadata_json).expect("json");
    assert_eq!(
        meta_batch.get("e2ee").and_then(serde_json::Value::as_bool),
        Some(true)
    );
    assert_eq!(meta_batch.get("e2ee_desync"), None);
    assert_eq!(
        read_preview(&storage, "room-rec-batch").await.as_deref(),
        Some("recovered plaintext")
    );
}
