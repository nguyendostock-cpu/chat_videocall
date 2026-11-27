//! Pure Functional Core for Batched Watermark Sync (4-branch directive planner, gap detection,
//! proto-to-SQLite record conversion; 0% SQL, 0% network I/O, 0% system clock).

use std::collections::HashMap;

use chat_proto::v1 as proto;

use crate::storage::{MessageRow, NewMessageRecord};
use crate::sync::outbox::SEND_STATUS_SENT;
use crate::transport::{SdkEvent, TimelineMarkerKind};

/// `local_meta` key persisting the monotonic `message_tombstones.id` cursor (`HRK-G2-02`).
pub const META_LAST_TOMBSTONE_ID: &str = "last_tombstone_id";
/// `local_meta` key persisting the edit sync cursor in Unix milliseconds (`BLK-G2-03`).
pub const META_LAST_EDIT_CURSOR_MS: &str = "last_edit_cursor_ms";

/// Maximum rooms packed into a single `SyncWatermarksRequest` frame (`api-design.md` §2.2).
pub const MAX_ROOMS_PER_WATERMARK_FRAME: usize = 500;
/// Default `inline_delta_threshold` requested from the server (`MED-G2-03`).
pub const DEFAULT_INLINE_DELTA_THRESHOLD: u32 = 20;
/// Default page size for `FetchDeltaRangeRequest` (`api-design.md` §2.2).
pub const DEFAULT_FETCH_DELTA_LIMIT: u32 = 200;

/// Aggregated statistics from a completed Batched Watermark Sync pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncSummary {
    pub rooms_synced: usize,
    pub messages_persisted: usize,
    pub edited_applied: usize,
    pub tombstones_applied: usize,
    pub conversations_removed: usize,
    pub gap_markers_inserted: usize,
    pub epoch_resets_applied: usize,
    pub discovered_conversation_ids: Vec<String>,
}

/// Pure deterministic 4-branch action plan derived from a server `RoomSyncStatus` directive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RoomSyncPlan {
    /// Branch 1: Room is already caught up (zero false alarms even when idle past server TTL).
    UpToDate { local_last_seq: u64 },
    /// Branch 2: Normal incremental catch-up via inline messages and/or `FetchDeltaRange`.
    DeltaAvailable {
        initial_cursor: u64,
        min_pull_floor: u64,
    },
    /// Branch 3: Client fell behind TTL retention window; insert `SYSTEM_SYNC_GAP` then catch up.
    SyncGapExpired {
        marker_seq: u64,
        min_pull_floor: u64,
    },
    /// Branch 4: Server epoch bumped (backup restore); insert `SYSTEM_EPOCH_RESET` at `(epoch, 0)`
    /// then catch up from `min_retained_seq`.
    TimelineEpochReset {
        initial_cursor: u64,
        min_pull_floor: u64,
    },
}

/// Deterministic 4-branch state transition for a single room's `RoomSyncStatus`.
#[must_use]
pub(super) fn plan_room_sync(
    status: &proto::RoomSyncStatus,
    existing_local_seq: u64,
) -> RoomSyncPlan {
    let directive = proto::SyncDirective::try_from(status.directive)
        .unwrap_or(proto::SyncDirective::Unspecified);

    match directive {
        proto::SyncDirective::UpToDate | proto::SyncDirective::Unspecified => {
            RoomSyncPlan::UpToDate {
                local_last_seq: existing_local_seq,
            }
        }
        proto::SyncDirective::DeltaAvailable => RoomSyncPlan::DeltaAvailable {
            initial_cursor: existing_local_seq,
            min_pull_floor: existing_local_seq.saturating_add(1),
        },
        proto::SyncDirective::SyncGapExpired => RoomSyncPlan::SyncGapExpired {
            marker_seq: status.min_retained_seq.saturating_sub(1),
            min_pull_floor: status.min_retained_seq,
        },
        proto::SyncDirective::TimelineEpochReset => RoomSyncPlan::TimelineEpochReset {
            initial_cursor: status.min_retained_seq.saturating_sub(1),
            min_pull_floor: status.min_retained_seq,
        },
    }
}

/// Outcome of inspecting a live pushed `MessageItem` against local `(epoch, local_last_seq)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LiveMessageAdvance {
    /// Contiguous or newer-epoch message: update `sync_state.local_last_seq` to `new_seq`.
    AdvanceCursor { new_seq: u64 },
    /// Same-epoch sequence gap detected: request missing range `[from_seq..=to_seq]`.
    GapDetected(proto::FetchDeltaRangeRequest),
}

/// Pure gap detector for real-time `MessageDeliver` pushes.
#[must_use]
pub(super) fn plan_live_message_advance(
    item: &proto::MessageItem,
    prev_epoch: u32,
    prev_seq: u64,
) -> LiveMessageAdvance {
    if item.timeline_epoch == prev_epoch && item.seq_id > prev_seq.saturating_add(1) {
        return LiveMessageAdvance::GapDetected(proto::FetchDeltaRangeRequest {
            conversation_id: item.conversation_id.clone(),
            timeline_epoch: item.timeline_epoch,
            from_seq_inclusive: prev_seq.saturating_add(1),
            to_seq_inclusive: item.seq_id.saturating_sub(1),
            limit: DEFAULT_FETCH_DELTA_LIMIT,
        });
    }

    let new_seq = if item.timeline_epoch == prev_epoch {
        prev_seq.max(item.seq_id)
    } else {
        item.seq_id
    };
    LiveMessageAdvance::AdvanceCursor { new_seq }
}

/// Pure idempotency check determining whether an incoming edit should overwrite `existing`.
#[must_use]
pub(super) fn should_apply_edit(existing: &MessageRow, incoming_edited_at_ms: i64) -> bool {
    existing.revoked_at_ms.is_none()
        && incoming_edited_at_ms > 0
        && existing
            .edited_at_ms
            .is_none_or(|prev| prev < incoming_edited_at_ms)
}

/// Pure helper deciding whether additional `FetchDeltaRange` pagination is required.
#[must_use]
pub(super) const fn needs_delta_pull(
    status: &proto::RoomSyncStatus,
    cursor_seq: u64,
    min_pull_floor: u64,
) -> Option<u64> {
    let can_pull = min_pull_floor <= status.server_head_seq
        && (status.has_more_delta || cursor_seq < status.server_head_seq);
    if !can_pull {
        return None;
    }
    let next = cursor_seq.saturating_add(1);
    Some(if min_pull_floor > next {
        min_pull_floor
    } else {
        next
    })
}

/// Converts a single Protobuf `MessageItem` into a `NewMessageRecord` and its UI `SdkEvent`.
#[must_use]
pub(super) fn convert_proto_message(
    item: &proto::MessageItem,
    existing_client_ids: &HashMap<String, String>,
) -> (NewMessageRecord, SdkEvent) {
    let client_id = existing_client_ids
        .get(&item.server_msg_id)
        .cloned()
        .unwrap_or_else(|| {
            if item.client_msg_id.is_empty() {
                item.server_msg_id.clone()
            } else {
                item.client_msg_id.clone()
            }
        });

    let revoked_at = (item.revoked_at_ms > 0).then_some(item.revoked_at_ms);
    let edited_at = (item.edited_at_ms > 0).then_some(item.edited_at_ms);
    let body_text = if revoked_at.is_some() || item.body_text.is_empty() {
        None
    } else {
        Some(item.body_text.clone())
    };
    let media_id = if revoked_at.is_some() {
        None
    } else {
        item.media
            .as_ref()
            .map(|m| m.media_id.clone())
            .filter(|id| !id.is_empty())
    };
    let server_msg_id = (!item.server_msg_id.is_empty()).then(|| item.server_msg_id.clone());

    let record = NewMessageRecord {
        server_msg_id: server_msg_id.clone(),
        client_msg_id: client_id.clone(),
        conversation_id: item.conversation_id.clone(),
        timeline_epoch: i64::from(item.timeline_epoch),
        seq_id: Some(i64::try_from(item.seq_id).unwrap_or(i64::MAX)),
        seq_sub_order: 0,
        sender_id: item.sender_id.clone(),
        msg_type: map_proto_msg_type(item.msg_type).to_owned(),
        body_text,
        media_id,
        reply_to_msg_id: (!item.reply_to_msg_id.is_empty()).then(|| item.reply_to_msg_id.clone()),
        metadata_json: build_message_metadata_json(item),
        send_status: SEND_STATUS_SENT.to_owned(),
        edited_at_ms: edited_at,
        revoked_at_ms: revoked_at,
        created_at_ms: item.created_at_ms,
    };
    let event = SdkEvent::MessageUpserted {
        conversation_id: item.conversation_id.clone(),
        client_msg_id: client_id,
        server_msg_id,
        seq_id: Some(item.seq_id),
        send_status: SEND_STATUS_SENT.to_owned(),
    };
    (record, event)
}

/// Builds a deterministic timeline marker record (`seq_sub_order = 1`, non-NULL `seq_id`).
#[must_use]
pub(super) fn build_timeline_marker_record(
    conversation_id: &str,
    timeline_epoch: u32,
    seq_id: u64,
    kind: TimelineMarkerKind,
    now_ms: i64,
) -> NewMessageRecord {
    let msg_type = match kind {
        TimelineMarkerKind::SyncGapExpired => "SYSTEM_SYNC_GAP",
        TimelineMarkerKind::EpochReset => "SYSTEM_EPOCH_RESET",
    };
    NewMessageRecord {
        server_msg_id: None,
        client_msg_id: format!("marker:{msg_type}:{conversation_id}:{timeline_epoch}:{seq_id}"),
        conversation_id: conversation_id.to_owned(),
        timeline_epoch: i64::from(timeline_epoch),
        seq_id: Some(i64::try_from(seq_id).unwrap_or(i64::MAX)),
        seq_sub_order: 1,
        sender_id: "system".to_owned(),
        msg_type: msg_type.to_owned(),
        body_text: None,
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        send_status: SEND_STATUS_SENT.to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms: now_ms,
    }
}

#[must_use]
pub(super) fn map_proto_msg_type(raw: i32) -> &'static str {
    match proto::MessageType::try_from(raw).unwrap_or(proto::MessageType::Text) {
        proto::MessageType::Media => "MEDIA",
        proto::MessageType::CallEvent => "CALL_EVENT",
        proto::MessageType::SystemGroup => "SYSTEM_GROUP",
        proto::MessageType::Unspecified | proto::MessageType::Text => "TEXT",
    }
}

#[must_use]
pub(super) fn map_proto_member_role(raw: i32) -> &'static str {
    match proto::MemberRole::try_from(raw).unwrap_or(proto::MemberRole::Member) {
        proto::MemberRole::Owner => "OWNER",
        proto::MemberRole::Admin => "ADMIN",
        proto::MemberRole::Unspecified | proto::MemberRole::Member => "MEMBER",
    }
}

#[must_use]
pub(super) fn build_message_metadata_json(item: &proto::MessageItem) -> String {
    let mut map = serde_json::Map::new();
    if let Some(ref media) = item.media {
        map.insert(
            "media".to_owned(),
            serde_json::json!({
                "media_id": media.media_id,
                "file_name": media.file_name,
                "mime_type": media.mime_type,
                "size_bytes": media.size_bytes,
                "width": media.width,
                "height": media.height,
                "has_thumbnail": media.has_thumbnail,
            }),
        );
    }
    if let Some(ref sys) = item.system_event {
        map.insert(
            "system_event".to_owned(),
            serde_json::json!({
                "event_kind": sys.event_kind,
                "actor_user_id": sys.actor_user_id,
                "target_user_id": sys.target_user_id,
                "new_role": map_proto_member_role(sys.new_role),
                "new_title": sys.new_title,
            }),
        );
    }
    if !item.e2ee_ciphertext.is_empty() {
        map.insert("e2ee".to_owned(), serde_json::Value::Bool(true));
    }
    if map.is_empty() {
        "{}".to_owned()
    } else {
        serde_json::Value::Object(map).to_string()
    }
}
