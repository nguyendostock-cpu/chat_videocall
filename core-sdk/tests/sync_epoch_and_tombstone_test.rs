//! Client sync integrity tests: offline edits, removed rooms, post-TTL revocation tombstones
//! wiping `FTS5`, `TIMELINE_EPOCH_RESET`, and `chk_messages_marker_seq` (`WP-11` Pillar 3 & 4).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::VecDeque;
use std::sync::Mutex;

use async_trait::async_trait;
use tempfile::tempdir;
use tokio::sync::mpsc;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use core_sdk::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    NewMessageRecord, PageDirection, SyncStateRow,
};
use core_sdk::sync::{META_LAST_EDIT_CURSOR_MS, META_LAST_TOMBSTONE_ID, WatermarkSyncEngine};
use core_sdk::transport::{SdkEvent, TransportError, WsTransport};

#[derive(Debug, Default)]
struct ScriptedWsTransport {
    replies: Mutex<VecDeque<proto::WirePayload>>,
}

impl ScriptedWsTransport {
    fn with_replies(items: Vec<proto::WirePayload>) -> Self {
        Self {
            replies: Mutex::new(items.into()),
        }
    }
}

#[async_trait]
impl WsTransport for ScriptedWsTransport {
    async fn send_request(
        &self,
        _payload: proto::WirePayload,
    ) -> Result<proto::WirePayload, TransportError> {
        Ok(self.replies.lock().unwrap().pop_front().expect("WS reply"))
    }

    async fn send_fire_and_forget(
        &self,
        _payload: proto::WirePayload,
    ) -> Result<(), TransportError> {
        Ok(())
    }
}

fn sample_conv(id: &str, epoch: i64, head_seq: i64) -> ConversationRow {
    ConversationRow {
        id: id.to_owned(),
        conv_type: "GROUP".to_owned(),
        title: Some(format!("Room {id}")),
        avatar_media_id: None,
        my_role: "MEMBER".to_owned(),
        current_epoch: epoch,
        server_head_seq: head_seq,
        last_read_seq_id: head_seq,
        unread_count: 0,
        muted_until_ms: None,
        last_message_preview: None,
        last_message_at_ms: Some(1_700_000_000_000),
        updated_at_ms: 1_700_000_000_000,
    }
}

fn sample_msg(conv_id: &str, epoch: i64, seq: i64, srv_id: &str, body: &str) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: Some(srv_id.to_owned()),
        client_msg_id: format!("cli-{srv_id}"),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: epoch,
        seq_id: Some(seq),
        seq_sub_order: 0,
        sender_id: "u-author".to_owned(),
        msg_type: "TEXT".to_owned(),
        body_text: Some(body.to_owned()),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        send_status: "SENT".to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms: 1_700_000_000_000 + seq,
    }
}

async fn seed_offline_device_fixture(storage: &LocalStorage) {
    for (id, seq) in [("c-keep", 2_i64), ("c-removed", 1), ("c-silent-35d", 50)] {
        storage
            .writer()
            .upsert_conversation(sample_conv(id, 1, seq))
            .await
            .unwrap();
        storage
            .writer()
            .upsert_sync_state(SyncStateRow {
                conversation_id: id.to_owned(),
                timeline_epoch: 1,
                local_last_seq: seq,
                gap_fill_from_seq: None,
                gap_fill_to_seq: None,
                sync_status: "IDLE".to_owned(),
                last_synced_at_ms: 1_700_000_000_000,
            })
            .await
            .unwrap();
    }
    for (cid, seq, sid, text) in [
        (
            "c-keep",
            1,
            "srv-secret-old",
            "mật mã kho bạc tuyệt mật đồng hồ",
        ),
        ("c-keep", 2, "srv-edit-1", "bản nháp cũ chưa sửa"),
        ("c-removed", 1, "srv-rem-1", "tin nhắn phòng bị xóa"),
    ] {
        storage
            .writer()
            .insert_message(sample_msg(cid, 1, seq, sid, text))
            .await
            .unwrap();
    }
}

fn build_offline_catchup_response() -> proto::SyncWatermarksResponse {
    let mk_up_to_date = |cid: &str, head: u64, min_ret: u64| proto::RoomSyncStatus {
        conversation_id: cid.to_owned(),
        directive: proto::SyncDirective::UpToDate as i32,
        server_epoch: 1,
        server_head_seq: head,
        min_retained_seq: min_ret,
        last_read_seq_id: head,
        unread_count: 0,
        inline_messages: Vec::new(),
        has_more_delta: false,
    };
    proto::SyncWatermarksResponse {
        statuses: vec![
            mk_up_to_date("c-silent-35d", 50, 51),
            mk_up_to_date("c-keep", 2, 3),
        ],
        tombstones: vec![proto::RevocationTombstone {
            conversation_id: "c-keep".to_owned(),
            server_msg_id: "srv-secret-old".to_owned(),
            timeline_epoch: 1,
            seq_id: 1,
            revoked_by: "u-author".to_owned(),
            revoked_at_ms: 1_700_500_000_000,
            tombstone_id: 77,
        }],
        server_tombstone_id: 77,
        discovered_conversation_ids: vec!["c-new-group".to_owned()],
        removed_conversation_ids: vec!["c-removed".to_owned()],
        edited_messages: vec![proto::MessageItem {
            server_msg_id: "srv-edit-1".to_owned(),
            conversation_id: "c-keep".to_owned(),
            timeline_epoch: 1,
            seq_id: 2,
            sender_id: "u-author".to_owned(),
            msg_type: proto::MessageType::Text as i32,
            body_text: "đồng bộ nội dung chính thức mới".to_owned(),
            created_at_ms: 1_700_000_000_002,
            edited_at_ms: 1_700_600_000_000,
            ..proto::MessageItem::default()
        }],
        server_edit_cursor_ms: 1_700_600_005_000,
    }
}

async fn assert_offline_catchup_fts_and_meta(storage: &LocalStorage) {
    let reader = storage.reader();
    for ghost in ["tuyet mat", "nhap cu"] {
        let hits = reader
            .search_messages_fts(ghost, None, 20, 0)
            .await
            .unwrap();
        assert!(hits.is_empty());
    }
    let updated = reader
        .search_messages_fts("dong bo chinh thuc", None, 20, 0)
        .await
        .unwrap();
    assert_eq!(updated.len(), 1);
    let convs = reader.list_conversations(20, None).await.unwrap();
    assert!(convs.iter().all(|c| c.id != "c-removed"));
    assert_eq!(
        reader.get_local_meta(META_LAST_TOMBSTONE_ID).await.unwrap(),
        Some("77".to_owned())
    );
    assert_eq!(
        reader
            .get_local_meta(META_LAST_EDIT_CURSOR_MS)
            .await
            .unwrap(),
        Some("1700600005000".to_owned())
    );
}

#[tokio::test]
async fn offline_catchup_applies_edits_removed_rooms_and_post_ttl_tombstones_wiping_fts5() {
    // Arrange
    let dir = tempdir().unwrap();
    let storage = DbConnectionFactory::new(DbConfig::new(
        dir.path().join("offline_catchup.db"),
        DeviceMemoryProfile::Mobile,
    ))
    .open_storage()
    .unwrap();
    seed_offline_device_fixture(&storage).await;
    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let engine = WatermarkSyncEngine::new(storage.clone(), Some(ev_tx));

    // Act
    let summary = engine
        .apply_sync_response(
            &ScriptedWsTransport::default(),
            build_offline_catchup_response(),
            1_700_700_000_000,
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(
        (
            summary.gap_markers_inserted,
            summary.tombstones_applied,
            summary.edited_applied,
            summary.conversations_removed
        ),
        (0, 1, 1, 1)
    );
    assert_offline_catchup_fts_and_meta(&storage).await;
    let mut saw_removed = false;
    while let Ok(ev) = ev_rx.try_recv() {
        if matches!(ev, SdkEvent::ConversationRemoved { ref conversation_id } if conversation_id == "c-removed")
        {
            saw_removed = true;
        }
    }
    assert!(saw_removed);
    storage.writer().shutdown().await.unwrap();
}

fn build_epoch_delta_batch() -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::DeltaBatch(proto::DeltaBatch {
            conversation_id: "c-epoch".to_owned(),
            timeline_epoch: 2,
            messages: (1..=2_u64)
                .map(|seq| proto::MessageItem {
                    server_msg_id: format!("srv-e2-{seq}"),
                    conversation_id: "c-epoch".to_owned(),
                    timeline_epoch: 2,
                    seq_id: seq,
                    sender_id: "u-peer".to_owned(),
                    msg_type: proto::MessageType::Text as i32,
                    body_text: format!("tin nhắn sau khôi phục số {seq}"),
                    created_at_ms: 1_700_800_000_000 + i64::try_from(seq).unwrap(),
                    ..proto::MessageItem::default()
                })
                .collect(),
            next_from_seq: 3,
            has_more: false,
        })),
    }
}

async fn seed_epoch_reset_fixture(storage: &LocalStorage) {
    storage
        .writer()
        .upsert_conversation(sample_conv("c-epoch", 1, 1_500))
        .await
        .unwrap();
    storage
        .writer()
        .insert_message(sample_msg(
            "c-epoch",
            1,
            1_500,
            "srv-e1-1500",
            "old epoch msg",
        ))
        .await
        .unwrap();

    // `chk_messages_marker_seq` must reject any marker with `seq_sub_order=1` and `seq_id=None`
    let mut bad_marker = sample_msg("c-epoch", 2, 0, "srv-none", "");
    bad_marker.server_msg_id = None;
    bad_marker.seq_id = None;
    bad_marker.seq_sub_order = 1;
    "SYSTEM_EPOCH_RESET".clone_into(&mut bad_marker.msg_type);
    bad_marker.body_text = None;
    assert!(
        storage
            .writer()
            .insert_timeline_marker(bad_marker)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn timeline_epoch_reset_and_marker_seq_constraint_recover_idempotently() {
    // Arrange
    let dir = tempdir().unwrap();
    let storage = DbConnectionFactory::new(DbConfig::new(
        dir.path().join("epoch_reset.db"),
        DeviceMemoryProfile::Desktop,
    ))
    .open_storage()
    .unwrap();
    seed_epoch_reset_fixture(&storage).await;

    let resp = proto::SyncWatermarksResponse {
        statuses: vec![proto::RoomSyncStatus {
            conversation_id: "c-epoch".to_owned(),
            directive: proto::SyncDirective::TimelineEpochReset as i32,
            server_epoch: 2,
            server_head_seq: 2,
            min_retained_seq: 1,
            last_read_seq_id: 0,
            unread_count: 2,
            inline_messages: Vec::new(),
            has_more_delta: true,
        }],
        ..proto::SyncWatermarksResponse::default()
    };

    // Act: run twice to prove idempotent marker insertion (`US-014` AC#3 & AC#4)
    let engine = WatermarkSyncEngine::new(storage.clone(), None);
    let transport = ScriptedWsTransport::with_replies(vec![
        build_epoch_delta_batch(),
        build_epoch_delta_batch(),
    ]);
    let s1 = engine
        .apply_sync_response(&transport, resp.clone(), 1_700_800_010_000)
        .await
        .unwrap();
    let s2 = engine
        .apply_sync_response(&transport, resp, 1_700_800_020_000)
        .await
        .unwrap();

    // Assert
    assert_eq!((s1.epoch_resets_applied, s2.epoch_resets_applied), (1, 0));
    let timeline = storage
        .reader()
        .get_messages_page("c-epoch", None, PageDirection::Older, 20)
        .await
        .unwrap();
    assert_eq!(timeline.len(), 4);
    assert_eq!(
        timeline
            .iter()
            .filter(|m| m.msg_type == "SYSTEM_EPOCH_RESET")
            .count(),
        1
    );
    let sync_st = storage
        .reader()
        .get_sync_state("c-epoch")
        .await
        .unwrap()
        .unwrap();
    assert_eq!((sync_st.timeline_epoch, sync_st.local_last_seq), (2, 2));
    storage.writer().shutdown().await.unwrap();
}
