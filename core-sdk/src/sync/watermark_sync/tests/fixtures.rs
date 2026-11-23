//! Shared mock WS transport, `SQLite` seeders, and response builders for `watermark_sync` tests.

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use tempfile::tempdir;
use tokio::sync::mpsc;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    NewMessageRecord, SyncStateRow,
};
use crate::transport::{CoreErrorCode, SdkEvent, TimelineMarkerKind, TransportError, WsTransport};

#[derive(Debug, Default)]
pub(super) struct MockSyncTransport {
    sync_response: Mutex<Option<proto::SyncWatermarksResponse>>,
    delta_batches: Mutex<HashMap<(String, u32, u64), proto::DeltaBatch>>,
    captured_sync_requests: Mutex<Vec<proto::SyncWatermarksRequest>>,
    pub(super) captured_delta_requests: Mutex<Vec<proto::FetchDeltaRangeRequest>>,
}

impl MockSyncTransport {
    pub(super) fn set_sync_response(&self, resp: proto::SyncWatermarksResponse) {
        *self.sync_response.lock().expect("lock") = Some(resp);
    }

    pub(super) fn add_delta_batch(
        &self,
        conv_id: &str,
        epoch: u32,
        from_seq: u64,
        batch: proto::DeltaBatch,
    ) {
        self.delta_batches
            .lock()
            .expect("lock")
            .insert((conv_id.to_owned(), epoch, from_seq), batch);
    }
}

#[async_trait]
impl WsTransport for MockSyncTransport {
    async fn send_request(
        &self,
        payload: proto::WirePayload,
    ) -> Result<proto::WirePayload, TransportError> {
        match payload.body {
            Some(wire_payload::Body::SyncWatermarksRequest(req)) => {
                self.captured_sync_requests.lock().expect("lock").push(req);
                let resp = self
                    .sync_response
                    .lock()
                    .expect("lock")
                    .clone()
                    .expect("mock sync response configured");
                Ok(proto::WirePayload {
                    body: Some(wire_payload::Body::SyncWatermarksResponse(resp)),
                })
            }
            Some(wire_payload::Body::FetchDeltaRangeRequest(req)) => {
                let key = (
                    req.conversation_id.clone(),
                    req.timeline_epoch,
                    req.from_seq_inclusive,
                );
                self.captured_delta_requests.lock().expect("lock").push(req);
                let batch = self
                    .delta_batches
                    .lock()
                    .expect("lock")
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| proto::DeltaBatch {
                        conversation_id: key.0,
                        timeline_epoch: key.1,
                        messages: Vec::new(),
                        next_from_seq: key.2,
                        has_more: false,
                    });
                Ok(proto::WirePayload {
                    body: Some(wire_payload::Body::DeltaBatch(batch)),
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

pub(super) fn setup_storage() -> (tempfile::TempDir, LocalStorage) {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("sync_test.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    let storage = factory.open_storage().expect("open storage");
    (dir, storage)
}

pub(super) fn seed_text_record(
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
        send_status: "SENT".to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms,
    }
}

pub(super) async fn seed_conv(storage: &LocalStorage, id: &str, epoch: i64, local_seq: i64) {
    storage
        .writer()
        .upsert_conversation(ConversationRow {
            id: id.to_owned(),
            conv_type: "GROUP".to_owned(),
            title: Some(format!("Room {id}")),
            avatar_media_id: None,
            my_role: "MEMBER".to_owned(),
            current_epoch: epoch,
            server_head_seq: local_seq,
            last_read_seq_id: 0,
            unread_count: 0,
            muted_until_ms: None,
            last_message_preview: None,
            last_message_at_ms: Some(1_000),
            updated_at_ms: 1_000,
        })
        .await
        .expect("upsert conv");
    storage
        .writer()
        .upsert_sync_state(SyncStateRow {
            conversation_id: id.to_owned(),
            timeline_epoch: epoch,
            local_last_seq: local_seq,
            gap_fill_from_seq: None,
            gap_fill_to_seq: None,
            sync_status: "IDLE".to_owned(),
            last_synced_at_ms: 1_000,
        })
        .await
        .expect("upsert sync state");
}

pub(super) fn make_proto_msg(
    conv_id: &str,
    epoch: u32,
    seq: u64,
    body: &str,
) -> proto::MessageItem {
    proto::MessageItem {
        server_msg_id: format!("srv-{conv_id}-e{epoch}-s{seq}"),
        client_msg_id: format!("cli-{conv_id}-e{epoch}-s{seq}"),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: epoch,
        seq_id: seq,
        sender_id: "u1".to_owned(),
        msg_type: proto::MessageType::Text as i32,
        body_text: body.to_owned(),
        media: None,
        reply_to_msg_id: String::new(),
        created_at_ms: 10_000 + i64::try_from(seq).expect("seq fits"),
        edited_at_ms: 0,
        revoked_at_ms: 0,
        e2ee_ciphertext: Vec::new(),
        system_event: None,
    }
}

pub(super) fn build_edit_tombstone_remove_response() -> proto::SyncWatermarksResponse {
    let mut sys_msg = make_proto_msg("room-keep", 1, 3, "");
    sys_msg.msg_type = proto::MessageType::SystemGroup as i32;
    sys_msg.system_event = Some(proto::ConversationEvent {
        conversation_id: "room-keep".to_owned(),
        event_kind: "MEMBER_ADDED".to_owned(),
        actor_user_id: "u1".to_owned(),
        target_user_id: "u-new".to_owned(),
        new_role: proto::MemberRole::Admin as i32,
        new_title: String::new(),
        timeline_epoch: 1,
        seq_id: 3,
    });
    proto::SyncWatermarksResponse {
        statuses: vec![proto::RoomSyncStatus {
            conversation_id: "room-keep".to_owned(),
            directive: proto::SyncDirective::DeltaAvailable as i32,
            server_epoch: 1,
            server_head_seq: 3,
            min_retained_seq: 1,
            last_read_seq_id: 2,
            unread_count: 1,
            inline_messages: vec![sys_msg],
            has_more_delta: false,
        }],
        tombstones: vec![proto::RevocationTombstone {
            conversation_id: "room-keep".to_owned(),
            server_msg_id: "srv-revoke".to_owned(),
            timeline_epoch: 1,
            seq_id: 2,
            revoked_by: "u1".to_owned(),
            revoked_at_ms: 5_000,
            tombstone_id: 42,
        }],
        server_tombstone_id: 42,
        discovered_conversation_ids: vec![],
        removed_conversation_ids: vec!["room-kicked".to_owned()],
        edited_messages: vec![proto::MessageItem {
            server_msg_id: "srv-edit".to_owned(),
            client_msg_id: "cli-edit".to_owned(),
            conversation_id: "room-keep".to_owned(),
            timeline_epoch: 1,
            seq_id: 1,
            sender_id: "u1".to_owned(),
            msg_type: proto::MessageType::Text as i32,
            body_text: "đồng bộ phiên bản mới".to_owned(),
            created_at_ms: 1_100,
            edited_at_ms: 4_500,
            ..proto::MessageItem::default()
        }],
        server_edit_cursor_ms: 4_500,
    }
}

pub(super) fn configure_gap_expired_mock(transport: &MockSyncTransport) {
    transport.set_sync_response(proto::SyncWatermarksResponse {
        statuses: vec![proto::RoomSyncStatus {
            conversation_id: "room-gap".to_owned(),
            directive: proto::SyncDirective::SyncGapExpired as i32,
            server_epoch: 1,
            server_head_seq: 52,
            min_retained_seq: 50,
            last_read_seq_id: 10,
            unread_count: 3,
            inline_messages: vec![],
            has_more_delta: true,
        }],
        ..proto::SyncWatermarksResponse::default()
    });
    transport.add_delta_batch(
        "room-gap",
        1,
        50,
        proto::DeltaBatch {
            conversation_id: "room-gap".to_owned(),
            timeline_epoch: 1,
            messages: vec![
                make_proto_msg("room-gap", 1, 50, "ttl window 50"),
                make_proto_msg("room-gap", 1, 51, "ttl window 51"),
                make_proto_msg("room-gap", 1, 52, "ttl window 52"),
            ],
            next_from_seq: 53,
            has_more: false,
        },
    );
}

pub(super) fn configure_epoch_reset_mock(transport: &MockSyncTransport) {
    transport.set_sync_response(proto::SyncWatermarksResponse {
        statuses: vec![proto::RoomSyncStatus {
            conversation_id: "room-epoch".to_owned(),
            directive: proto::SyncDirective::TimelineEpochReset as i32,
            server_epoch: 2,
            server_head_seq: 12,
            min_retained_seq: 11,
            last_read_seq_id: 0,
            unread_count: 2,
            inline_messages: vec![],
            has_more_delta: true,
        }],
        ..proto::SyncWatermarksResponse::default()
    });
    transport.add_delta_batch(
        "room-epoch",
        2,
        11,
        proto::DeltaBatch {
            conversation_id: "room-epoch".to_owned(),
            timeline_epoch: 2,
            messages: vec![
                make_proto_msg("room-epoch", 2, 11, "new epoch msg 11"),
                make_proto_msg("room-epoch", 2, 12, "new epoch msg 12"),
            ],
            next_from_seq: 13,
            has_more: false,
        },
    );
}

pub(super) async fn fts_hit_count(storage: &LocalStorage, conv_id: &str, query: &str) -> usize {
    storage
        .reader()
        .search_messages_fts(query, Some(conv_id.to_owned()), 10, 0)
        .await
        .expect("fts query")
        .len()
}

pub(super) fn count_marker_events(
    ev_rx: &mut mpsc::Receiver<SdkEvent>,
    kind: TimelineMarkerKind,
) -> usize {
    let mut count = 0_usize;
    while let Ok(ev) = ev_rx.try_recv() {
        if matches!(ev, SdkEvent::TimelineMarkerInserted { kind: k, .. } if k == kind) {
            count += 1;
        }
    }
    count
}
