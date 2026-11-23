//! Internal `CoreEvent` union and flat zero-`freezed` FRB v2 `CoreEventEnvelope` (`api-design.md` §4.2).

use std::fmt;

use super::dto::{ConnectionStateDto, MediaTransferStateDto, TimelineMarkerKindDto};
use super::dto_calls::CallSignalEventDto;
use super::dto_chat::{ConversationSummaryDto, MessageDto};
use super::error::CoreErrorCode;

/// Reactive events pushed internally inside `core-sdk` before flat FFI envelope translation.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum CoreEvent {
    ConnectionStateChanged {
        state: ConnectionStateDto,
    },
    ForceLoggedOut {
        code: CoreErrorCode,
        user_hint_key: String,
    },
    ConversationUpserted {
        conversation: ConversationSummaryDto,
    },
    ConversationRemoved {
        conversation_id: String,
    },
    ConversationMembersChanged {
        conversation_id: String,
    },
    MessageUpserted {
        message: Box<MessageDto>,
    },
    MessageRevoked {
        conversation_id: String,
        server_msg_id: String,
    },
    TimelineMarkerInserted {
        conversation_id: String,
        kind: TimelineMarkerKindDto,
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
        state: MediaTransferStateDto,
        local_path: Option<String>,
    },
    CallSignalReceived {
        event: CallSignalEventDto,
    },
    SfuEventReceived {
        room_id: String,
        event_type: String,
        peer_user_id: String,
        json_payload: String,
    },
    SecretStoreSaveRequested {
        refresh_token: Option<String>,
    },
    UserBlockSynced {
        user_id: String,
        is_blocked: bool,
    },
}

impl CoreEvent {
    fn fmt_extended_variant(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimelineMarkerInserted {
                conversation_id,
                kind,
            } => write!(f, "TimelineMarkerInserted({conversation_id}, {kind:?})"),
            Self::ReadReceiptUpdated {
                conversation_id,
                user_id,
                last_read_seq_id,
            } => write!(
                f,
                "ReadReceiptUpdated({conversation_id}, {user_id}, {last_read_seq_id})"
            ),
            Self::MediaTransferProgress {
                media_id, state, ..
            } => write!(f, "MediaTransferProgress({media_id}, {state:?})"),
            Self::CallSignalReceived { event } => write!(f, "CallSignalReceived({event:?})"),
            Self::SfuEventReceived {
                room_id,
                event_type,
                peer_user_id,
                ..
            } => write!(
                f,
                "SfuEventReceived({room_id}, {event_type}, peer={peer_user_id})"
            ),
            Self::SecretStoreSaveRequested { refresh_token } => write!(
                f,
                "SecretStoreSaveRequested(has_token={})",
                refresh_token.is_some()
            ),
            Self::UserBlockSynced {
                user_id,
                is_blocked,
            } => write!(f, "UserBlockSynced({user_id}, is_blocked={is_blocked})"),
            _ => Ok(()),
        }
    }
}

impl fmt::Debug for CoreEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConnectionStateChanged { state } => {
                write!(f, "ConnectionStateChanged({state:?})")
            }
            Self::ForceLoggedOut {
                code,
                user_hint_key,
            } => write!(f, "ForceLoggedOut({code:?}, {user_hint_key})"),
            Self::ConversationUpserted { conversation } => {
                write!(f, "ConversationUpserted({})", conversation.id)
            }
            Self::ConversationRemoved { conversation_id } => {
                write!(f, "ConversationRemoved({conversation_id})")
            }
            Self::ConversationMembersChanged { conversation_id } => {
                write!(f, "ConversationMembersChanged({conversation_id})")
            }
            Self::MessageUpserted { message } => write!(
                f,
                "MessageUpserted({}, {}, {})",
                message.conversation_id, message.local_rowid, message.send_status
            ),
            Self::MessageRevoked {
                conversation_id,
                server_msg_id,
            } => write!(f, "MessageRevoked({conversation_id}, {server_msg_id})"),
            other => other.fmt_extended_variant(f),
        }
    }
}

/// Discriminator tag for [`CoreEventEnvelope`] (C-style enum requiring zero `freezed` codegen).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoreEventKind {
    ConnectionStateChanged,
    ForceLoggedOut,
    ConversationUpserted,
    ConversationRemoved,
    ConversationMembersChanged,
    MessageUpserted,
    MessageRevoked,
    TimelineMarkerInserted,
    ReadReceiptUpdated,
    MediaTransferProgress,
    CallSignalReceived,
    SfuEventReceived,
    SecretStoreSaveRequested,
}

/// Flat Zero-PII FFI envelope streamed via `StreamSink<CoreEventEnvelope>` to Flutter.
#[derive(Clone, PartialEq, Eq)]
pub struct CoreEventEnvelope {
    pub kind: CoreEventKind,
    pub state: Option<ConnectionStateDto>,
    pub error_code: Option<CoreErrorCode>,
    pub user_hint_key: Option<String>,
    pub conversation: Option<ConversationSummaryDto>,
    pub conversation_id: Option<String>,
    pub message: Option<MessageDto>,
    pub server_msg_id: Option<String>,
    pub marker_kind: Option<TimelineMarkerKindDto>,
    pub user_id: Option<String>,
    pub last_read_seq_id: Option<u64>,
    pub media_id: Option<String>,
    pub transferred_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub transfer_state: Option<MediaTransferStateDto>,
    pub local_path: Option<String>,
    pub call_event: Option<CallSignalEventDto>,
    pub room_id: Option<String>,
    pub sfu_event_type: Option<String>,
    pub sfu_peer_user_id: Option<String>,
    pub sfu_json_payload: Option<String>,
    pub refresh_token: Option<String>,
}

impl fmt::Debug for CoreEventEnvelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoreEventEnvelope")
            .field("kind", &self.kind)
            .field("state", &self.state)
            .field("error_code", &self.error_code)
            .field("conversation_id", &self.conversation_id)
            .field("media_id", &self.media_id)
            .field("room_id", &self.room_id)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .finish_non_exhaustive()
    }
}

impl CoreEventEnvelope {
    fn empty(kind: CoreEventKind) -> Self {
        Self {
            kind,
            state: None,
            error_code: None,
            user_hint_key: None,
            conversation: None,
            conversation_id: None,
            message: None,
            server_msg_id: None,
            marker_kind: None,
            user_id: None,
            last_read_seq_id: None,
            media_id: None,
            transferred_bytes: None,
            total_bytes: None,
            transfer_state: None,
            local_path: None,
            call_event: None,
            room_id: None,
            sfu_event_type: None,
            sfu_peer_user_id: None,
            sfu_json_payload: None,
            refresh_token: None,
        }
    }

    pub(crate) fn try_from_core_event(event: CoreEvent) -> Option<Self> {
        if matches!(event, CoreEvent::UserBlockSynced { .. }) {
            return None;
        }
        Some(Self::from_core_event(event))
    }

    pub(crate) fn from_core_event(event: CoreEvent) -> Self {
        match event {
            CoreEvent::ConnectionStateChanged { state } => {
                let mut out = Self::empty(CoreEventKind::ConnectionStateChanged);
                out.state = Some(state);
                out
            }
            CoreEvent::ForceLoggedOut {
                code,
                user_hint_key,
            } => {
                let mut out = Self::empty(CoreEventKind::ForceLoggedOut);
                out.error_code = Some(code);
                out.user_hint_key = Some(user_hint_key);
                out
            }
            CoreEvent::ConversationUpserted { conversation } => {
                let mut out = Self::empty(CoreEventKind::ConversationUpserted);
                out.conversation = Some(conversation);
                out
            }
            CoreEvent::ConversationRemoved { conversation_id } => {
                let mut out = Self::empty(CoreEventKind::ConversationRemoved);
                out.conversation_id = Some(conversation_id);
                out
            }
            CoreEvent::ConversationMembersChanged { conversation_id } => {
                let mut out = Self::empty(CoreEventKind::ConversationMembersChanged);
                out.conversation_id = Some(conversation_id);
                out
            }
            CoreEvent::MessageUpserted { message } => {
                let mut out = Self::empty(CoreEventKind::MessageUpserted);
                out.message = Some(*message);
                out
            }
            CoreEvent::MessageRevoked {
                conversation_id,
                server_msg_id,
            } => {
                let mut out = Self::empty(CoreEventKind::MessageRevoked);
                out.conversation_id = Some(conversation_id);
                out.server_msg_id = Some(server_msg_id);
                out
            }
            other => Self::from_extended_core_event(other),
        }
    }

    fn from_extended_core_event(event: CoreEvent) -> Self {
        match event {
            CoreEvent::TimelineMarkerInserted {
                conversation_id,
                kind,
            } => {
                let mut out = Self::empty(CoreEventKind::TimelineMarkerInserted);
                out.conversation_id = Some(conversation_id);
                out.marker_kind = Some(kind);
                out
            }
            CoreEvent::ReadReceiptUpdated {
                conversation_id,
                user_id,
                last_read_seq_id,
            } => {
                let mut out = Self::empty(CoreEventKind::ReadReceiptUpdated);
                out.conversation_id = Some(conversation_id);
                out.user_id = Some(user_id);
                out.last_read_seq_id = Some(last_read_seq_id);
                out
            }
            CoreEvent::MediaTransferProgress {
                media_id,
                transferred_bytes,
                total_bytes,
                state,
                local_path,
            } => {
                let mut out = Self::empty(CoreEventKind::MediaTransferProgress);
                out.media_id = Some(media_id);
                out.transferred_bytes = Some(transferred_bytes);
                out.total_bytes = Some(total_bytes);
                out.transfer_state = Some(state);
                out.local_path = local_path;
                out
            }
            other => Self::from_call_or_secret_event(other),
        }
    }

    fn from_call_or_secret_event(event: CoreEvent) -> Self {
        match event {
            CoreEvent::CallSignalReceived { event } => {
                let mut out = Self::empty(CoreEventKind::CallSignalReceived);
                out.call_event = Some(event);
                out
            }
            CoreEvent::SfuEventReceived {
                room_id,
                event_type,
                peer_user_id,
                json_payload,
            } => {
                let mut out = Self::empty(CoreEventKind::SfuEventReceived);
                out.room_id = Some(room_id);
                out.sfu_event_type = Some(event_type);
                out.sfu_peer_user_id = Some(peer_user_id);
                out.sfu_json_payload = Some(json_payload);
                out
            }
            CoreEvent::SecretStoreSaveRequested { refresh_token } => {
                let mut out = Self::empty(CoreEventKind::SecretStoreSaveRequested);
                out.refresh_token = refresh_token;
                out
            }
            _ => Self::empty(CoreEventKind::ConnectionStateChanged),
        }
    }
}
