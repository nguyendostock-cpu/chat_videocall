//! Unit tests for Outbox Functional Core (`domain.rs`) and per-room FIFO `OutboxDispatcher`.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use tempfile::tempdir;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    NewMessageRecord, PageDirection,
};
use crate::transport::{BackoffConfig, CoreErrorCode, SdkEvent, TransportError, WsTransport};

use super::domain::{
    compute_next_retry_at_ms, is_permanent_outbox_error, map_permanent_message_status,
};
use super::{
    OUTBOX_STATUS_FAILED_PERMANENT, OutboundMediaMeta, OutboxDispatcher,
    SEND_STATUS_FAILED_NO_PERMISSION, SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE, SEND_STATUS_SENT,
};

#[derive(Debug, Default)]
struct MockOutboxTransport {
    sent_client_ids: Mutex<Vec<String>>,
    edit_requests: Mutex<Vec<proto::EditMessageRequest>>,
    revoke_requests: Mutex<Vec<proto::RevokeMessageRequest>>,
    fail_for_body: Mutex<Vec<(String, CoreErrorCode)>>,
    next_seq: Mutex<u64>,
}

impl MockOutboxTransport {
    fn set_failure_for_body(&self, body: &str, code: CoreErrorCode) {
        self.fail_for_body
            .lock()
            .expect("lock")
            .push((body.to_owned(), code));
    }

    fn handle_send_msg(
        &self,
        req: proto::SendMessageRequest,
    ) -> Result<proto::WirePayload, TransportError> {
        self.sent_client_ids
            .lock()
            .expect("lock")
            .push(req.client_msg_id.clone());
        let fail = self
            .fail_for_body
            .lock()
            .expect("lock")
            .iter()
            .find(|(b, _)| b == &req.body_text)
            .map(|(_, c)| *c);
        if let Some(code) = fail {
            return Err(TransportError::new(code, "simulated failure"));
        }
        let seq = {
            let mut guard = self.next_seq.lock().expect("lock");
            *guard += 1;
            *guard
        };
        Ok(proto::WirePayload {
            body: Some(wire_payload::Body::SendMessageAck(proto::SendMessageAck {
                conversation_id: req.conversation_id,
                client_msg_id: req.client_msg_id,
                server_msg_id: format!("srv-{seq}"),
                timeline_epoch: 1,
                seq_id: seq,
                created_at_ms: 5_000,
                is_duplicate: false,
            })),
        })
    }
}

#[async_trait]
impl WsTransport for MockOutboxTransport {
    async fn send_request(
        &self,
        payload: proto::WirePayload,
    ) -> Result<proto::WirePayload, TransportError> {
        match payload.body {
            Some(wire_payload::Body::SendMessageRequest(req)) => self.handle_send_msg(req),
            Some(wire_payload::Body::EditMessageRequest(req)) => {
                let (conv, msg_id) = (req.conversation_id.clone(), req.server_msg_id.clone());
                self.edit_requests.lock().expect("lock").push(req);
                Ok(proto::WirePayload {
                    body: Some(wire_payload::Body::EditMessageAck(proto::EditMessageAck {
                        conversation_id: conv,
                        server_msg_id: msg_id,
                        edited_at_ms: 9_000,
                    })),
                })
            }
            Some(wire_payload::Body::RevokeMessageRequest(req)) => {
                let (conv, msg_id) = (req.conversation_id.clone(), req.server_msg_id.clone());
                self.revoke_requests.lock().expect("lock").push(req);
                Ok(proto::WirePayload {
                    body: Some(wire_payload::Body::RevokeMessageAck(
                        proto::RevokeMessageAck {
                            conversation_id: conv,
                            server_msg_id: msg_id,
                            revoked_at_ms: 9_500,
                        },
                    )),
                })
            }
            _ => Err(TransportError::new(CoreErrorCode::Internal, "unexpected")),
        }
    }

    async fn send_fire_and_forget(
        &self,
        _payload: proto::WirePayload,
    ) -> Result<(), TransportError> {
        Ok(())
    }
}

async fn setup_storage() -> (tempfile::TempDir, LocalStorage) {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("outbox_test.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    let storage = factory.open_storage().expect("open storage");
    for cid in ["room-a", "room-b"] {
        storage
            .writer()
            .upsert_conversation(ConversationRow {
                id: cid.to_owned(),
                conv_type: "DIRECT".to_owned(),
                title: Some(cid.to_owned()),
                avatar_media_id: None,
                my_role: "MEMBER".to_owned(),
                current_epoch: 1,
                server_head_seq: 0,
                last_read_seq_id: 0,
                unread_count: 0,
                muted_until_ms: None,
                last_message_preview: None,
                last_message_at_ms: Some(1_000),
                updated_at_ms: 1_000,
            })
            .await
            .expect("upsert conv");
    }
    (dir, storage)
}

async fn query_outbox_status(storage: &LocalStorage, client_msg_id: &str) -> String {
    let cid = client_msg_id.to_owned();
    storage
        .reader()
        .execute(move |conn| {
            let s: String = conn.query_row(
                "SELECT status FROM outbox_queue WHERE client_msg_id = ?1",
                rusqlite::params![cid],
                |r| r.get(0),
            )?;
            Ok(s)
        })
        .await
        .expect("query outbox status")
}

#[test]
fn outbox_domain_classifies_permanent_errors_and_computes_retry_backoff() {
    // Arrange & Act & Assert
    assert!(is_permanent_outbox_error(CoreErrorCode::Forbidden));
    assert!(is_permanent_outbox_error(CoreErrorCode::PayloadTooLarge));
    assert!(!is_permanent_outbox_error(CoreErrorCode::RateLimited));
    assert!(!is_permanent_outbox_error(
        CoreErrorCode::ServiceUnavailable
    ));
    assert_eq!(
        map_permanent_message_status(CoreErrorCode::PayloadTooLarge),
        SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        map_permanent_message_status(CoreErrorCode::Forbidden),
        SEND_STATUS_FAILED_NO_PERMISSION
    );
    assert_eq!(
        compute_next_retry_at_ms(BackoffConfig::default(), 0, None, 1_000),
        1_500
    );
    assert_eq!(
        compute_next_retry_at_ms(BackoffConfig::default(), 2, Some(7_000), 1_000),
        8_000
    );
}

async fn enqueue_isolation_scenario(
    dispatcher: &OutboxDispatcher,
) -> (String, String, String, String) {
    let m1 = dispatcher
        .enqueue_text_message("room-a", "u1", "forbidden-msg", None, 1_000)
        .await
        .expect("enqueue m1");
    let m2 = dispatcher
        .enqueue_text_message("room-a", "u1", "oversized-msg", None, 1_001)
        .await
        .expect("enqueue m2");
    let m3 = dispatcher
        .enqueue_text_message("room-a", "u1", "ok-after-permanent-in-room-a", None, 1_002)
        .await
        .expect("enqueue m3");
    let m4 = dispatcher
        .enqueue_text_message("room-b", "u1", "ok-in-room-b", None, 1_003)
        .await
        .expect("enqueue m4");
    assert_eq!(
        Uuid::parse_str(&m1.client_msg_id)
            .expect("uuid")
            .get_version_num(),
        7
    );
    (
        m1.client_msg_id,
        m2.client_msg_id,
        m3.client_msg_id,
        m4.client_msg_id,
    )
}

async fn assert_isolation_persisted_state(
    storage: &LocalStorage,
    id1: &str,
    id2: &str,
    id3: &str,
    id4: &str,
) {
    let pending_a = storage
        .reader()
        .get_pending_messages("room-a")
        .await
        .expect("pending a");
    let committed_a = storage
        .reader()
        .get_messages_page("room-a", None, PageDirection::Older, 10)
        .await
        .expect("committed a");
    let committed_b = storage
        .reader()
        .get_messages_page("room-b", None, PageDirection::Older, 10)
        .await
        .expect("committed b");
    let ready_after = storage
        .reader()
        .get_ready_outbox_items(9_999, 20)
        .await
        .expect("ready");

    assert!(ready_after.is_empty());
    assert_eq!(pending_a.len(), 2);
    assert_eq!(
        (
            pending_a[0].client_msg_id.as_str(),
            pending_a[0].send_status.as_str()
        ),
        (id1, SEND_STATUS_FAILED_NO_PERMISSION)
    );
    assert_eq!(
        (
            pending_a[1].client_msg_id.as_str(),
            pending_a[1].send_status.as_str()
        ),
        (id2, SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE)
    );
    assert_eq!(
        (
            committed_a.len(),
            committed_a[0].client_msg_id.as_str(),
            committed_a[0].send_status.as_str()
        ),
        (1, id3, SEND_STATUS_SENT)
    );
    assert_eq!(
        (
            committed_b.len(),
            committed_b[0].client_msg_id.as_str(),
            committed_b[0].send_status.as_str()
        ),
        (1, id4, SEND_STATUS_SENT)
    );
    assert_eq!(
        query_outbox_status(storage, id1).await,
        OUTBOX_STATUS_FAILED_PERMANENT
    );
}

#[tokio::test]
async fn outbox_isolates_403_and_413_permanent_errors_without_blocking_same_or_other_rooms() {
    // Arrange
    let (_dir, storage) = setup_storage().await;
    let (ev_tx, _ev_rx) = mpsc::channel(32);
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), Some(ev_tx));
    let transport = Arc::new(MockOutboxTransport::default());
    transport.set_failure_for_body("forbidden-msg", CoreErrorCode::Forbidden);
    transport.set_failure_for_body("oversized-msg", CoreErrorCode::PayloadTooLarge);
    let (id1, id2, id3, id4) = enqueue_isolation_scenario(&dispatcher).await;

    // Act
    let report = dispatcher
        .drain_ready(transport.as_ref(), 2_000, 20)
        .await
        .expect("drain");

    // Assert
    assert_eq!(
        (
            report.permanent_failed_count,
            report.sent_count,
            report.paused_rooms_count
        ),
        (2, 2, 0)
    );
    assert_isolation_persisted_state(&storage, &id1, &id2, &id3, &id4).await;
}

fn seed_sent_text_record(
    conv_id: &str,
    srv_id: &str,
    cli_id: &str,
    epoch: i64,
    seq: i64,
    body: &str,
    created_at_ms: i64,
) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: Some(srv_id.to_owned()),
        client_msg_id: cli_id.to_owned(),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: epoch,
        seq_id: Some(seq),
        seq_sub_order: 0,
        sender_id: "u1".to_owned(),
        msg_type: "TEXT".to_owned(),
        body_text: Some(body.to_owned()),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        send_status: SEND_STATUS_SENT.to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms,
    }
}

fn assert_partition_key_requests(transport: &MockOutboxTransport) {
    let edits = transport.edit_requests.lock().expect("lock");
    assert_eq!(edits.len(), 1);
    assert_eq!(
        (
            edits[0].timeline_epoch,
            edits[0].seq_id,
            edits[0].original_created_at_ms
        ),
        (3, 77, 1_700_000_123_456)
    );
    let revokes = transport.revoke_requests.lock().expect("lock");
    assert_eq!(revokes.len(), 1);
    assert_eq!(
        (
            revokes[0].timeline_epoch,
            revokes[0].seq_id,
            revokes[0].original_created_at_ms
        ),
        (3, 77, 1_700_000_123_456)
    );
}

#[tokio::test]
async fn outbox_edit_and_revoke_read_partition_key_fields_from_sqlite() {
    let (_dir, storage) = setup_storage().await;
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), None);
    let transport = Arc::new(MockOutboxTransport::default());

    let msg = seed_sent_text_record(
        "room-a",
        "srv-42",
        "cli-42",
        3,
        77,
        "bản gốc",
        1_700_000_123_456,
    );
    let _ = storage
        .writer()
        .insert_message(msg)
        .await
        .expect("seed msg");
    let _ = dispatcher
        .enqueue_edit_message("room-a", "srv-42", "đã chỉnh sửa", 2_000)
        .await
        .expect("edit");
    let _ = dispatcher
        .enqueue_revoke_message("room-a", "srv-42", 2_001)
        .await
        .expect("revoke");
    let report = dispatcher
        .drain_ready(transport.as_ref(), 3_000, 10)
        .await
        .expect("drain");

    assert_eq!(report.sent_count, 2);
    assert_partition_key_requests(&transport);
    let conv = storage
        .reader()
        .get_conversation("room-a")
        .await
        .expect("conv")
        .expect("present");
    assert_eq!(
        conv.last_message_preview.as_deref(),
        Some("\u{001F}p1|revoked")
    );
}

#[tokio::test]
async fn outbox_media_meta_updates_preview_at_0ms() {
    let (_dir, storage) = setup_storage().await;
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), None);

    let enq = dispatcher
        .enqueue_media_message(
            "room-a",
            "u1",
            OutboundMediaMeta {
                media_id: "media-99".to_owned(),
                file_name: "sunset.jpg".to_owned(),
                mime_type: "image/jpeg".to_owned(),
                size_bytes: 2048,
                width: 800,
                height: 600,
                has_thumbnail: true,
                local_file_path: Some("/tmp/sunset.jpg".to_owned()),
            },
            Some("Hoàng hôn".to_owned()),
            None,
            4_000,
        )
        .await
        .expect("enqueue media");

    let conv = storage
        .reader()
        .get_conversation("room-a")
        .await
        .expect("conv")
        .expect("present");
    let msg = storage
        .reader()
        .get_message_by_client_id("room-a", &enq.client_msg_id)
        .await
        .expect("msg")
        .expect("present");
    assert_eq!(
        conv.last_message_preview.as_deref(),
        Some("\u{001F}p1|media|image|Hoàng hôn")
    );
    assert!(msg.metadata_json.contains("\"mime_type\":\"image/jpeg\""));
}

#[tokio::test]
async fn outbox_edit_ack_refreshes_preview_and_emits_conversation_upserted() {
    let (_dir, storage) = setup_storage().await;
    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), Some(ev_tx));
    let transport = Arc::new(MockOutboxTransport::default());

    let _ = storage
        .writer()
        .insert_message(seed_sent_text_record(
            "room-b",
            "srv-edit-ack",
            "cli-edit-ack",
            1,
            5,
            "before edit",
            5_000,
        ))
        .await
        .expect("seed");
    let _ = dispatcher
        .enqueue_edit_message("room-b", "srv-edit-ack", "after edit ack", 6_000)
        .await
        .expect("enqueue edit");
    let _ = dispatcher
        .drain_ready(transport.as_ref(), 6_500, 10)
        .await
        .expect("drain");

    let conv_b = storage
        .reader()
        .get_conversation("room-b")
        .await
        .expect("conv b")
        .expect("present");
    assert_eq!(
        conv_b.last_message_preview.as_deref(),
        Some("after edit ack")
    );
    let mut saw_room_b_upsert = false;
    while let Ok(ev) = ev_rx.try_recv() {
        if matches!(
            ev,
            SdkEvent::ConversationUpserted { ref conversation_id } if conversation_id == "room-b"
        ) {
            saw_room_b_upsert = true;
        }
    }
    assert!(saw_room_b_upsert);
}
