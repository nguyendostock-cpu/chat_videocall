//! Conversation, Group RBAC, message timeline, media metadata, and FTS5 search DTOs for FRB v2.

use std::fmt;

use super::dto::TimelineMarkerKindDto;

/// Group conversation RBAC role (`OWNER`, `ADMIN`, `MEMBER`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemberRoleDto {
    Owner,
    Admin,
    Member,
}

impl MemberRoleDto {
    /// Returns the wire/SQLite uppercase role string.
    #[must_use]
    pub(crate) const fn as_wire_str(self) -> &'static str {
        match self {
            Self::Owner => "OWNER",
            Self::Admin => "ADMIN",
            Self::Member => "MEMBER",
        }
    }

    /// Parses a wire/SQLite role string.
    #[must_use]
    pub(crate) fn from_wire_str(raw: &str) -> Self {
        match raw.to_ascii_uppercase().as_str() {
            "OWNER" => Self::Owner,
            "ADMIN" => Self::Admin,
            _ => Self::Member,
        }
    }
}

/// Keyset pagination direction for [`super::messages::get_messages_page`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageDirectionDto {
    Before,
    After,
}

/// Message kind exposed to Flutter UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageTypeDto {
    Text,
    Media,
    CallEvent,
    SystemGroup,
}

/// Input payload for [`super::conversations::create_conversation`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateConversationInput {
    pub is_group: bool,
    pub title: Option<String>,
    pub member_user_ids: Vec<String>,
}

/// Summary row for a 1-1 or group conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationSummaryDto {
    pub id: String,
    pub is_group: bool,
    pub title: String,
    pub unread_count: u32,
    pub last_message_at_ms: Option<i64>,
    pub avatar_media_id: Option<String>,
    pub my_role: Option<MemberRoleDto>,
    pub last_message_preview: Option<String>,
    pub current_epoch: u32,
    pub server_head_seq: u64,
    pub last_read_seq_id: u64,
}

/// Member entry inside [`ConversationDetailDto`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationMemberDto {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub role: MemberRoleDto,
}

/// Full conversation summary + member roster (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationDetailDto {
    pub summary: ConversationSummaryDto,
    pub members: Vec<ConversationMemberDto>,
}

/// Attachment metadata embedded in [`MessageDto`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaMetadataDto {
    pub media_id: String,
    pub file_name: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub has_thumbnail: bool,
}

/// Group system event metadata embedded in `SYSTEM_GROUP` messages (`HRK-G2-02`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationEventDto {
    pub conversation_id: String,
    pub event_kind: String,
    pub actor_user_id: String,
    pub target_user_id: String,
    pub new_role: Option<MemberRoleDto>,
    pub new_title: Option<String>,
    pub timeline_epoch: u32,
    pub seq_id: u64,
}

/// Message record projected across FRB v2 (`Zero-PII` Debug hides `body_text`).
#[derive(Clone, PartialEq, Eq)]
pub struct MessageDto {
    pub local_rowid: i64,
    pub server_msg_id: Option<String>,
    pub client_msg_id: Option<String>,
    pub conversation_id: String,
    pub sender_id: String,
    pub msg_type: MessageTypeDto,
    pub timeline_epoch: u32,
    pub seq_id: Option<u64>,
    pub seq_sub_order: u32,
    pub body_text: Option<String>,
    pub media_id: Option<String>,
    pub media: Option<MediaMetadataDto>,
    pub reply_to_msg_id: Option<String>,
    pub send_status: String,
    pub created_at_ms: i64,
    pub edited_at_ms: Option<i64>,
    pub revoked_at_ms: Option<i64>,
    pub system_event: Option<ConversationEventDto>,
    pub marker_kind: Option<TimelineMarkerKindDto>,
}

impl fmt::Debug for MessageDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageDto")
            .field("local_rowid", &self.local_rowid)
            .field("server_msg_id", &self.server_msg_id)
            .field("client_msg_id", &self.client_msg_id)
            .field("conversation_id", &self.conversation_id)
            .field("sender_id", &self.sender_id)
            .field("msg_type", &self.msg_type)
            .field("timeline_epoch", &self.timeline_epoch)
            .field("seq_id", &self.seq_id)
            .field("send_status", &self.send_status)
            .field("body_text", &self.body_text.as_ref().map(|_| "[REDACTED]"))
            .field("media_id", &self.media_id)
            .field("marker_kind", &self.marker_kind)
            .finish_non_exhaustive()
    }
}

/// Full-text search match returned by [`super::messages::search_messages_fts`] (`US-015`).
#[derive(Clone, PartialEq, Eq)]
pub struct FtsSearchHitDto {
    pub local_rowid: i64,
    pub conversation_id: String,
    pub snippet: String,
    pub created_at_ms: i64,
    pub server_msg_id: Option<String>,
    pub sender_id: Option<String>,
}

impl fmt::Debug for FtsSearchHitDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FtsSearchHitDto")
            .field("local_rowid", &self.local_rowid)
            .field("conversation_id", &self.conversation_id)
            .field("snippet", &"[REDACTED]")
            .field("created_at_ms", &self.created_at_ms)
            .field("server_msg_id", &self.server_msg_id)
            .field("sender_id", &self.sender_id)
            .finish()
    }
}
