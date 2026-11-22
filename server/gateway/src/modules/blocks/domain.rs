//! Pure Functional Core for user block sync events (`G1-D3`).

use uuid::Uuid;

use chat_proto::v1 as proto;

/// Builds a protobuf [`proto::UserBlockSyncEvent`] for multi-device synchronization.
#[must_use]
pub(crate) fn build_block_sync_event(
    blocked_user_id: Uuid,
    is_blocked: bool,
    updated_at_ms: i64,
) -> proto::UserBlockSyncEvent {
    proto::UserBlockSyncEvent {
        blocked_user_id: blocked_user_id.to_string(),
        is_blocked,
        updated_at_ms,
    }
}
