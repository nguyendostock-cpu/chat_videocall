//! Wave 4C.1A integration tests: `OutboxDispatcher` E2EE wire encryption (retaining `SQLite` FTS5
//! plaintext), `WatermarkSyncEngine` inbound decryption + `DecryptionDesync` metadata, and
//! `TelemetryCollector::record` Zero-PII queueing (`BLK-G3-P4-01`, `MED-G3-P4-02`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chat_proto::v1::{self as proto, wire_payload};
use tempfile::tempdir;

use core_sdk::e2ee::{E2eeCipherEnvelope, GroupSenderKeyStore, MessageDecryptOutcome};
use core_sdk::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
};
use core_sdk::sync::{
    InboundDecryptResult, InboundE2eeDecryptor, OutboxDispatcher, OutboxE2eeEncryptor,
    WatermarkSyncEngine,
};
use core_sdk::telemetry::{
    TelemetryCollector, TelemetryCollectorConfig, TelemetryEvent, TelemetryPlatform,
    TelemetryTransportMode,
};
use core_sdk::transport::{BackoffConfig, CoreErrorCode, TransportError, WsTransport};

#[derive(Debug)]
struct MockSenderKeyBridge {
    sender_store: Mutex<GroupSenderKeyStore>,
    receiver_store: Mutex<GroupSenderKeyStore>,
    conv_id: String,
}

#[async_trait]
impl OutboxE2eeEncryptor for MockSenderKeyBridge {
    async fn encrypt_for_wire(
        &self,
        conversation_id: &str,
        plaintext: &str,
    ) -> Result<Option<Vec<u8>>, TransportError> {
        if conversation_id != self.conv_id {
            return Ok(None);
        }
        let mut guard = self
            .sender_store
            .lock()
            .map_err(|_| TransportError::new(CoreErrorCode::Internal, "lock"))?;
        let env = guard
            .encrypt_group_message(conversation_id, plaintext.as_bytes())
            .map_err(|_| TransportError::new(CoreErrorCode::Internal, "encrypt"))?;
        env.encode_bytes()
            .map(Some)
            .map_err(|_| TransportError::new(CoreErrorCode::Internal, "encode"))
    }
}

#[async_trait]
impl InboundE2eeDecryptor for MockSenderKeyBridge {
    async fn decrypt_incoming(&self, item: &proto::MessageItem) -> InboundDecryptResult {
        let Ok(env) = E2eeCipherEnvelope::decode_bytes(&item.e2ee_ciphertext) else {
            return InboundDecryptResult::Desync {
                reason: "MALFORMED".to_owned(),
            };
        };
        let Ok(mut guard) = self.receiver_store.lock() else {
            return InboundDecryptResult::Desync {
                reason: "LOCK".to_owned(),
            };
        };
        match guard.decrypt_group_message(&item.conversation_id, &item.sender_id, &env) {
            MessageDecryptOutcome::Decrypted(plain) => InboundDecryptResult::Plaintext(
                String::from_utf8_lossy(plain.expose()).into_owned(),
            ),
            MessageDecryptOutcome::Desync(d) => InboundDecryptResult::Desync {
                reason: format!("{:?}", d.reason),
            },
        }
    }
}

#[derive(Debug, Default)]
struct CaptureSendTransport {
    captured: Mutex<Vec<proto::SendMessageRequest>>,
}

#[async_trait]
impl WsTransport for CaptureSendTransport {
    async fn send_request(
        &self,
        payload: proto::WirePayload,
    ) -> Result<proto::WirePayload, TransportError> {
        let Some(wire_payload::Body::SendMessageRequest(req)) = payload.body else {
            return Err(TransportError::new(CoreErrorCode::InvalidInput, "send"));
        };
        if let Ok(mut guard) = self.captured.lock() {
            guard.push(req.clone());
        }
        Ok(proto::WirePayload {
            body: Some(wire_payload::Body::SendMessageAck(proto::SendMessageAck {
                client_msg_id: req.client_msg_id,
                server_msg_id: "srv-e2ee-1".to_owned(),
                conversation_id: req.conversation_id,
                timeline_epoch: 1,
                seq_id: 1,
                created_at_ms: 1_760_000_000_000,
                is_duplicate: false,
            })),
        })
    }

    async fn send_fire_and_forget(&self, _: proto::WirePayload) -> Result<(), TransportError> {
        Ok(())
    }
}

fn build_e2ee_item(
    server_msg_id: &str,
    client_msg_id: &str,
    seq_id: u64,
    ciphertext: Vec<u8>,
) -> proto::MessageItem {
    proto::MessageItem {
        server_msg_id: server_msg_id.to_owned(),
        client_msg_id: client_msg_id.to_owned(),
        conversation_id: "conv-e2ee".to_owned(),
        timeline_epoch: 1,
        seq_id,
        sender_id: "u-alice".to_owned(),
        msg_type: proto::MessageType::Text as i32,
        body_text: String::new(),
        media: None,
        reply_to_msg_id: String::new(),
        edited_at_ms: 0,
        revoked_at_ms: 0,
        created_at_ms: 1_760_000_000_000,
        system_event: None,
        e2ee_ciphertext: ciphertext,
    }
}

async fn open_pair_dbs(dir: &std::path::Path) -> (LocalStorage, LocalStorage) {
    let a = DbConnectionFactory::new(DbConfig::new(
        dir.join("a.db"),
        DeviceMemoryProfile::Desktop,
    ))
    .open_storage()
    .expect("a");
    let b = DbConnectionFactory::new(DbConfig::new(
        dir.join("b.db"),
        DeviceMemoryProfile::Desktop,
    ))
    .open_storage()
    .expect("b");
    let conv = ConversationRow {
        id: "conv-e2ee".to_owned(),
        conv_type: "GROUP".to_owned(),
        title: Some("E2EE Room".to_owned()),
        avatar_media_id: None,
        my_role: "MEMBER".to_owned(),
        current_epoch: 1,
        server_head_seq: 0,
        last_read_seq_id: 0,
        unread_count: 0,
        muted_until_ms: None,
        last_message_preview: None,
        last_message_at_ms: Some(1_760_000_000_000),
        updated_at_ms: 1_760_000_000_000,
    };
    a.writer()
        .upsert_conversation(conv.clone())
        .await
        .expect("conv a");
    b.writer().upsert_conversation(conv).await.expect("conv b");
    (a, b)
}

#[tokio::test]
async fn outbox_e2ee_encrypts_wire_and_watermark_decrypts_or_marks_desync() {
    let dir = tempdir().expect("tempdir");
    let (alice_db, bob_db) = open_pair_dbs(dir.path()).await;

    let mut alice_sk = GroupSenderKeyStore::new();
    let dist = alice_sk
        .create_own_sender_key("conv-e2ee", "u-alice", "dev-a1")
        .expect("sk");
    let mut bob_sk = GroupSenderKeyStore::new();
    bob_sk.import_distribution(&dist).expect("imp");

    let bridge = Arc::new(MockSenderKeyBridge {
        sender_store: Mutex::new(alice_sk),
        receiver_store: Mutex::new(bob_sk),
        conv_id: "conv-e2ee".to_owned(),
    });
    let outbox = OutboxDispatcher::new(alice_db.clone(), BackoffConfig::default(), None)
        .with_e2ee_encryptor(Arc::clone(&bridge) as Arc<dyn OutboxE2eeEncryptor>);
    let sync = WatermarkSyncEngine::new(bob_db.clone(), None)
        .with_e2ee_decryptor(Arc::clone(&bridge) as Arc<dyn InboundE2eeDecryptor>);

    let _ = outbox
        .enqueue_text_message(
            "conv-e2ee",
            "u-alice",
            "Bí mật tiếng Việt E2EE",
            None,
            1_760_000_000_000,
        )
        .await
        .expect("enq");
    let hits = alice_db
        .reader()
        .search_messages_fts("bi mat tieng viet", Some("conv-e2ee".to_owned()), 10, 0)
        .await
        .expect("fts");
    assert_eq!(hits.len(), 1);

    let tx = CaptureSendTransport::default();
    let report = outbox
        .drain_ready(&tx, 1_760_000_001_000, 10)
        .await
        .expect("drain");
    assert_eq!(report.sent_count, 1);
    let sent = tx.captured.lock().expect("lock").pop().expect("req");
    assert!(sent.body_text.is_empty() && !sent.e2ee_ciphertext.is_empty());
    assert_bob_decrypt_and_desync(&bob_db, &sync, &sent.client_msg_id, sent.e2ee_ciphertext).await;
}

async fn assert_bob_decrypt_and_desync(
    bob_db: &LocalStorage,
    sync: &WatermarkSyncEngine,
    client_msg_id: &str,
    ciphertext: Vec<u8>,
) {
    let item_ok = build_e2ee_item("srv-e2ee-1", client_msg_id, 1, ciphertext);
    let _ = sync
        .apply_live_message(&item_ok, 1_760_000_002_000)
        .await
        .expect("ok");
    let ok_row = bob_db
        .reader()
        .get_message_by_server_id("conv-e2ee", "srv-e2ee-1")
        .await
        .expect("r")
        .expect("m");
    assert_eq!(ok_row.body_text.as_deref(), Some("Bí mật tiếng Việt E2EE"));

    let item_bad = build_e2ee_item("srv-e2ee-bad", "cli-bad", 2, b"{corrupt}".to_vec());
    let _ = sync
        .apply_live_message(&item_bad, 1_760_000_003_000)
        .await
        .expect("bad");
    let bad_row = bob_db
        .reader()
        .get_message_by_server_id("conv-e2ee", "srv-e2ee-bad")
        .await
        .expect("r")
        .expect("m");
    assert_eq!(bad_row.body_text, None);
    let meta: HashMap<String, serde_json::Value> =
        serde_json::from_str(&bad_row.metadata_json).expect("json");
    assert_eq!(
        meta.get("e2ee_desync"),
        Some(&serde_json::Value::Bool(true))
    );
}

#[test]
fn telemetry_collector_records_zero_pii_events_when_opted_in() {
    let mut cfg = TelemetryCollectorConfig::new(TelemetryPlatform::Windows, "0.4.0");
    cfg.opt_in = true;
    cfg.sample_rate_bps = 10_000;
    cfg.transport_mode = TelemetryTransportMode::WssOnly;
    let collector = TelemetryCollector::new(cfg);

    assert!(collector.record(TelemetryEvent::sqlite_health(
        1_760_000_004_000,
        0,
        4096,
        None
    )));
    assert!(collector.record(TelemetryEvent::storage_eviction(1_760_000_005_000)));
    assert!(collector.record(TelemetryEvent::e2ee_desync_recovery(1_760_000_006_000)));
    assert_eq!(collector.status().queued_events, 3);
}
