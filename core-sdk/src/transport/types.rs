//! Shared transport lifecycle enums and domain [`SdkEvent`] emitted to `WP-10` FRB v2 facade.

use chat_proto::v1 as proto;

use super::CoreErrorCode;

/// WebSocket connection lifecycle state emitted to Flutter UI (`api-design.md` §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Connected,
    Offline,
    Draining,
}

/// Deterministic timeline marker categories persisted with `seq_sub_order = 1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineMarkerKind {
    SyncGapExpired,
    EpochReset,
}

/// Streaming media transfer phase reported to UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaTransferState {
    InProgress,
    Completed,
    Failed,
}

/// Domain events emitted by `transport/`, `sync/`, and `media/` for `WP-10` to forward onto
/// FRB v2 `StreamSink<CoreEvent>` (`api-design.md` §4.2).
#[derive(Debug, Clone, PartialEq)]
pub enum SdkEvent {
    ConnectionStateChanged {
        state: ConnectionState,
    },
    ForceLoggedOut {
        code: CoreErrorCode,
        user_hint_key: String,
    },
    ConversationUpserted {
        conversation_id: String,
    },
    ConversationRemoved {
        conversation_id: String,
    },
    ConversationMembersChanged {
        conversation_id: String,
    },
    MessageUpserted {
        conversation_id: String,
        client_msg_id: String,
        server_msg_id: Option<String>,
        seq_id: Option<u64>,
        send_status: String,
    },
    MessageRevoked {
        conversation_id: String,
        server_msg_id: String,
    },
    TimelineMarkerInserted {
        conversation_id: String,
        kind: TimelineMarkerKind,
    },
    ReadReceiptUpdated {
        conversation_id: String,
        user_id: String,
        last_read_seq_id: u64,
    },
    MediaTransferProgress {
        media_id: String,
        transferred_bytes: u64,
        total_bytes: u64,
        state: MediaTransferState,
        local_path: Option<String>,
    },
    UserBlockSynced {
        blocked_user_id: String,
        is_blocked: bool,
        updated_at_ms: i64,
    },
    TypingReceived {
        conversation_id: String,
        user_id: String,
        is_typing: bool,
    },
    ServerDraining {
        reconnect_delay_ms: u64,
        reason: String,
    },
    CallSignalPayload {
        payload: Box<proto::WirePayload>,
    },
}
