//! Pure Functional Core for watermark classification, read-ack sorting, and room evaluation
//! (0% SQL, 0% Clock).

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Utc};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;

use super::types::{
    DEFAULT_DELTA_PAGE_LIMIT, DEFAULT_INLINE_DELTA_THRESHOLD, EDIT_CURSOR_LOOKBACK_MS,
    EvaluatedRoom, LateralInlineTarget, MAX_DELTA_PAGE_LIMIT, MAX_INLINE_DELTA_THRESHOLD,
    MAX_INLINE_HOT_ROOMS, MAX_READ_ACK_CURSORS, NormalizedReadCursor, UserConversationState,
    ValidatedDeltaRangeRequest,
};

mod mapper;

pub use mapper::stored_row_to_proto_message;
pub(super) use mapper::{group_messages_by_conv, stored_tombstone_to_proto};

/// Deterministic 4-branch `min_retained_seq_id` classifier (`database-design.md` §1.5, `ADR-007`).
///
/// Guarantees:
/// 1. Room idle past TTL (`head = 50, min_retained = 51, local = 50`) -> `UpToDate` (0 false alarms).
/// 2. Client caught up right before retained window (`head = 60, min_retained = 51, local = 50`)
///    -> `DeltaAvailable`.
/// 3. Client fell behind retained window (`head = 60, min_retained = 51, local = 49`)
///    -> `SyncGapExpired`.
/// 4. Post-backup restore (`server_epoch != client_epoch || local_last_seq > server_head_seq`)
///    -> `TimelineEpochReset`.
#[must_use]
pub const fn classify_room_sync(
    server_epoch: u32,
    server_head_seq: u64,
    min_retained_seq: u64,
    client_epoch: u32,
    local_last_seq: u64,
) -> proto::SyncDirective {
    if server_epoch != client_epoch || local_last_seq > server_head_seq {
        proto::SyncDirective::TimelineEpochReset
    } else if local_last_seq == server_head_seq {
        proto::SyncDirective::UpToDate
    } else if local_last_seq.saturating_add(1) < min_retained_seq {
        proto::SyncDirective::SyncGapExpired
    } else {
        proto::SyncDirective::DeltaAvailable
    }
}

/// Computes the safety-overlapped edit cursor timestamp (`>= 5000ms` lookback, `BLK-G2-03`).
#[must_use]
pub const fn compute_edit_lookback_ms(last_edit_cursor_ms: i64) -> i64 {
    if last_edit_cursor_ms <= EDIT_CURSOR_LOOKBACK_MS {
        0
    } else {
        last_edit_cursor_ms - EDIT_CURSOR_LOOKBACK_MS
    }
}

/// Normalizes client `inline_delta_threshold` to `1..=MAX_INLINE_DELTA_THRESHOLD`.
#[must_use]
pub const fn normalize_inline_threshold(requested: u32) -> u32 {
    if requested == 0 {
        DEFAULT_INLINE_DELTA_THRESHOLD
    } else if requested > MAX_INLINE_DELTA_THRESHOLD {
        MAX_INLINE_DELTA_THRESHOLD
    } else {
        requested
    }
}

/// Normalizes `FetchDeltaRangeRequest.limit` to `1..=MAX_DELTA_PAGE_LIMIT` (`<= 200`).
#[must_use]
pub const fn normalize_delta_limit(requested: u32) -> u32 {
    if requested == 0 {
        DEFAULT_DELTA_PAGE_LIMIT
    } else if requested > MAX_DELTA_PAGE_LIMIT {
        MAX_DELTA_PAGE_LIMIT
    } else {
        requested
    }
}

/// Computes unread message count safely within the active `timeline_epoch`.
#[must_use]
pub fn compute_unread_count(
    server_epoch: u32,
    server_head_seq: u64,
    last_read_epoch: u32,
    last_read_seq_id: u64,
) -> u32 {
    let raw = match last_read_epoch.cmp(&server_epoch) {
        Ordering::Equal => server_head_seq.saturating_sub(last_read_seq_id),
        Ordering::Less => server_head_seq,
        Ordering::Greater => 0,
    };
    u32::try_from(raw).unwrap_or(u32::MAX)
}

/// Validates, merges duplicates (keeping the most advanced cursor per room), and sorts strictly
/// by `conversation_id ASC` to prevent cross-room AB/BA deadlocks during `BatchReadAck` (`MED-G2-01`).
pub fn prepare_sorted_read_cursors(
    cursors: &[proto::ReadCursor],
) -> Result<Vec<NormalizedReadCursor>, AppError> {
    if cursors.len() > MAX_READ_ACK_CURSORS {
        return Err(AppError::InvalidInput {
            message: format!("BatchReadAck exceeds maximum {MAX_READ_ACK_CURSORS} cursors"),
        });
    }

    let mut by_conv: BTreeMap<Uuid, (u32, u64)> = BTreeMap::new();
    for cursor in cursors {
        let conv_id =
            Uuid::parse_str(&cursor.conversation_id).map_err(|_| AppError::InvalidInput {
                message: "invalid conversation_id in BatchReadAck".to_owned(),
            })?;
        if conv_id.is_nil() || cursor.timeline_epoch == 0 {
            return Err(AppError::InvalidInput {
                message: "ReadCursor requires non-nil conversation_id and timeline_epoch >= 1"
                    .to_owned(),
            });
        }
        let candidate = (cursor.timeline_epoch, cursor.last_read_seq_id);
        by_conv
            .entry(conv_id)
            .and_modify(|existing| {
                if candidate > *existing {
                    *existing = candidate;
                }
            })
            .or_insert(candidate);
    }

    // `BTreeMap<Uuid, _>` iterates strictly in ascending `conversation_id ASC` order.
    Ok(by_conv
        .into_iter()
        .map(
            |(conversation_id, (timeline_epoch, last_read_seq_id))| NormalizedReadCursor {
                conversation_id,
                timeline_epoch,
                last_read_seq_id,
            },
        )
        .collect())
}

pub(super) fn parse_client_watermarks(
    rooms: &[proto::RoomWatermark],
) -> Result<Vec<(Uuid, u32, u64)>, AppError> {
    let mut parsed = Vec::with_capacity(rooms.len());
    let mut seen = HashSet::with_capacity(rooms.len());
    for room in rooms {
        let conv_id =
            Uuid::parse_str(&room.conversation_id).map_err(|_| AppError::InvalidInput {
                message: "invalid conversation_id in SyncWatermarksRequest".to_owned(),
            })?;
        if conv_id.is_nil() {
            return Err(AppError::InvalidInput {
                message: "nil conversation_id in SyncWatermarksRequest".to_owned(),
            });
        }
        if seen.insert(conv_id) {
            parsed.push((conv_id, room.client_epoch, room.local_last_seq));
        }
    }
    Ok(parsed)
}

pub(super) fn compute_membership_diff(
    client_rooms: &[(Uuid, u32, u64)],
    server_convs: &[UserConversationState],
    server_by_id: &HashMap<Uuid, &UserConversationState>,
) -> (Vec<String>, Vec<String>) {
    let client_id_set: HashSet<Uuid> = client_rooms.iter().map(|r| r.0).collect();
    let discovered = server_convs
        .iter()
        .filter(|row| !client_id_set.contains(&row.conversation_id))
        .map(|row| row.conversation_id.to_string())
        .collect();
    let mut removed_ids: Vec<Uuid> = client_rooms
        .iter()
        .filter(|(conv_id, _, _)| !server_by_id.contains_key(conv_id))
        .map(|(conv_id, _, _)| *conv_id)
        .collect();
    removed_ids.sort_unstable();
    removed_ids.dedup();
    let removed = removed_ids.into_iter().map(|id| id.to_string()).collect();
    (discovered, removed)
}

pub(super) fn evaluate_requested_rooms(
    client_rooms: &[(Uuid, u32, u64)],
    server_by_id: &HashMap<Uuid, &UserConversationState>,
) -> Result<Vec<EvaluatedRoom>, AppError> {
    let mut out = Vec::with_capacity(client_rooms.len());
    for &(conv_id, client_epoch, local_last_seq) in client_rooms {
        let Some(server) = server_by_id.get(&conv_id) else {
            continue;
        };
        out.push(evaluate_single_room(
            conv_id,
            client_epoch,
            local_last_seq,
            server,
        )?);
    }
    Ok(out)
}

pub(super) fn select_hottest_lateral_targets(
    evaluated: &[EvaluatedRoom],
    server_by_id: &HashMap<Uuid, &UserConversationState>,
) -> Vec<LateralInlineTarget> {
    let mut candidates: Vec<(Option<DateTime<Utc>>, LateralInlineTarget)> = evaluated
        .iter()
        .filter(|room| room.directive == proto::SyncDirective::DeltaAvailable)
        .map(|room| {
            let last_msg = server_by_id
                .get(&room.conversation_id)
                .and_then(|state| state.last_message_at);
            (
                last_msg,
                LateralInlineTarget {
                    conversation_id: room.conversation_id,
                    timeline_epoch: room.server_epoch,
                    local_last_seq: room.local_last_seq,
                },
            )
        })
        .collect();

    // Sort by most recent activity DESC, then deterministic conversation_id ASC, cap at 10 (`MED-G2-03`).
    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.conversation_id.cmp(&b.1.conversation_id))
    });
    candidates
        .into_iter()
        .take(MAX_INLINE_HOT_ROOMS)
        .map(|(_, target)| target)
        .collect()
}

pub(super) fn build_room_statuses(
    evaluated: &[EvaluatedRoom],
    inline_by_conv: &mut HashMap<Uuid, Vec<proto::MessageItem>>,
    lateral_set: &HashSet<Uuid>,
) -> Vec<proto::RoomSyncStatus> {
    evaluated
        .iter()
        .map(|room| {
            let inline_messages = inline_by_conv
                .remove(&room.conversation_id)
                .unwrap_or_default();
            let has_more_delta = match room.directive {
                proto::SyncDirective::UpToDate | proto::SyncDirective::Unspecified => false,
                proto::SyncDirective::DeltaAvailable => {
                    if lateral_set.contains(&room.conversation_id) {
                        inline_messages
                            .last()
                            .is_none_or(|last| last.seq_id < room.server_head_seq)
                    } else {
                        true
                    }
                }
                proto::SyncDirective::SyncGapExpired | proto::SyncDirective::TimelineEpochReset => {
                    room.server_head_seq >= room.min_retained_seq
                }
            };
            proto::RoomSyncStatus {
                conversation_id: room.conversation_id.to_string(),
                directive: room.directive as i32,
                server_epoch: room.server_epoch,
                server_head_seq: room.server_head_seq,
                min_retained_seq: room.min_retained_seq,
                last_read_seq_id: room.last_read_seq_id,
                unread_count: room.unread_count,
                inline_messages,
                has_more_delta,
            }
        })
        .collect()
}

pub(super) fn parse_delta_range_request(
    req: &proto::FetchDeltaRangeRequest,
) -> Result<ValidatedDeltaRangeRequest, AppError> {
    let conversation_id =
        Uuid::parse_str(&req.conversation_id).map_err(|_| AppError::InvalidInput {
            message: "invalid conversation_id in FetchDeltaRangeRequest".to_owned(),
        })?;
    if conversation_id.is_nil() || req.timeline_epoch == 0 {
        return Err(AppError::InvalidInput {
            message:
                "FetchDeltaRangeRequest requires valid conversation_id and timeline_epoch >= 1"
                    .to_owned(),
        });
    }
    if req.to_seq_inclusive > 0 && req.to_seq_inclusive < req.from_seq_inclusive {
        return Err(AppError::InvalidInput {
            message: "to_seq_inclusive must be 0 or >= from_seq_inclusive".to_owned(),
        });
    }
    Ok(ValidatedDeltaRangeRequest {
        conversation_id,
        timeline_epoch: req.timeline_epoch,
        from_seq_inclusive: req.from_seq_inclusive,
        to_seq_inclusive: req.to_seq_inclusive,
        limit: normalize_delta_limit(req.limit),
    })
}

fn evaluate_single_room(
    conversation_id: Uuid,
    client_epoch: u32,
    local_last_seq: u64,
    server: &UserConversationState,
) -> Result<EvaluatedRoom, AppError> {
    let server_epoch = u32::try_from(server.timeline_epoch).map_err(|_| {
        AppError::Internal(Box::new(std::io::Error::other("negative timeline_epoch")))
    })?;
    let server_head_seq = u64::try_from(server.head_seq_id)
        .map_err(|_| AppError::Internal(Box::new(std::io::Error::other("negative head_seq_id"))))?;
    let min_retained_seq = u64::try_from(server.min_retained_seq_id).map_err(|_| {
        AppError::Internal(Box::new(std::io::Error::other(
            "negative min_retained_seq_id",
        )))
    })?;
    let last_read_epoch = u32::try_from(server.last_read_epoch).unwrap_or(1);
    let last_read_seq_id = u64::try_from(server.last_read_seq_id).unwrap_or(0);

    let directive = classify_room_sync(
        server_epoch,
        server_head_seq,
        min_retained_seq,
        client_epoch,
        local_last_seq,
    );
    let unread_count = compute_unread_count(
        server_epoch,
        server_head_seq,
        last_read_epoch,
        last_read_seq_id,
    );

    Ok(EvaluatedRoom {
        conversation_id,
        directive,
        server_epoch,
        server_head_seq,
        min_retained_seq,
        last_read_seq_id,
        unread_count,
        local_last_seq,
    })
}
