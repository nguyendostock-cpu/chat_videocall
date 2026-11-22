//! Pure internal mappers between `storage`/`transport` models and FRB v2 API DTOs.

use chat_proto::v1 as proto;
use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::storage::{
    ConversationRow, DeviceMemoryProfile, FtsSearchHit, MessageRow,
    PageDirection as StoragePageDirection,
};
use crate::transport::{
    AuthConfigResponse, AuthSessionResponse, BlockedUserResponse, ConnectionState,
    ConversationDetailResponse, ConversationMemberResponse, ConversationSummaryResponse,
    DeviceInfoResponse, InviteResponse, MediaTransferState, TimelineMarkerKind,
    UserProfileResponse,
};

use super::dto::{
    ClientPlatform, ConnectionStateDto, MediaTransferStateDto, TimelineMarkerKindDto,
};
use super::dto_auth::{
    AuthConfigDto, AuthSessionDto, BlockedUserDto, DeviceDto, InviteDto, InviteTypeDto,
    UserProfileDto,
};
use super::dto_chat::{
    ConversationDetailDto, ConversationEventDto, ConversationMemberDto, ConversationSummaryDto,
    FtsSearchHitDto, MediaMetadataDto, MemberRoleDto, MessageDto, MessageTypeDto, PageDirectionDto,
};

#[derive(Debug, Deserialize)]
struct StoredMetadataJson {
    #[serde(default)]
    media: Option<StoredMediaMetadata>,
    #[serde(default)]
    system_event: Option<StoredSystemEvent>,
}

#[derive(Debug, Deserialize)]
struct StoredMediaMetadata {
    media_id: String,
    file_name: String,
    mime_type: String,
    size_bytes: u64,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    has_thumbnail: bool,
}

#[derive(Debug, Deserialize)]
struct StoredSystemEvent {
    event_kind: String,
    actor_user_id: String,
    target_user_id: String,
    #[serde(default)]
    new_role: Option<String>,
    #[serde(default)]
    new_title: Option<String>,
}

/// Maps API [`ClientPlatform`] to storage [`DeviceMemoryProfile`].
#[must_use]
pub(super) const fn to_memory_profile(platform: ClientPlatform) -> DeviceMemoryProfile {
    if platform.is_mobile() {
        DeviceMemoryProfile::Mobile
    } else {
        DeviceMemoryProfile::Desktop
    }
}

/// Maps API [`ClientPlatform`] to Protobuf [`proto::Platform`].
#[must_use]
pub(super) const fn to_proto_platform(platform: ClientPlatform) -> proto::Platform {
    match platform {
        ClientPlatform::Windows => proto::Platform::Windows,
        ClientPlatform::Macos => proto::Platform::Macos,
        ClientPlatform::Linux => proto::Platform::Linux,
        ClientPlatform::Android => proto::Platform::Android,
        ClientPlatform::Ios => proto::Platform::Ios,
    }
}

/// Maps API [`PageDirectionDto`] to storage [`StoragePageDirection`].
#[must_use]
pub(super) const fn to_storage_page_direction(dir: PageDirectionDto) -> StoragePageDirection {
    match dir {
        PageDirectionDto::Before => StoragePageDirection::Older,
        PageDirectionDto::After => StoragePageDirection::Newer,
    }
}

/// Maps transport [`ConnectionState`] to FRB [`ConnectionStateDto`].
#[must_use]
pub(super) const fn map_connection_state(state: ConnectionState) -> ConnectionStateDto {
    match state {
        ConnectionState::Connecting => ConnectionStateDto::Connecting,
        ConnectionState::Connected => ConnectionStateDto::Connected,
        ConnectionState::Offline => ConnectionStateDto::Offline,
        ConnectionState::Draining => ConnectionStateDto::Draining,
    }
}

/// Maps transport [`TimelineMarkerKind`] to FRB [`TimelineMarkerKindDto`].
#[must_use]
pub(super) const fn map_marker_kind(kind: TimelineMarkerKind) -> TimelineMarkerKindDto {
    match kind {
        TimelineMarkerKind::SyncGapExpired => TimelineMarkerKindDto::SyncGapExpired,
        TimelineMarkerKind::EpochReset => TimelineMarkerKindDto::EpochReset,
    }
}

/// Maps transport [`MediaTransferState`] to FRB [`MediaTransferStateDto`].
#[must_use]
pub(super) const fn map_media_transfer_state(state: MediaTransferState) -> MediaTransferStateDto {
    match state {
        MediaTransferState::InProgress => MediaTransferStateDto::InProgress,
        MediaTransferState::Completed => MediaTransferStateDto::Completed,
        MediaTransferState::Failed => MediaTransferStateDto::Failed,
    }
}

/// Parses an RFC 3339 timestamp string into Unix milliseconds (`0` fallback if unparseable).
#[must_use]
pub(super) fn parse_rfc3339_ms(raw: &str) -> i64 {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc).timestamp_millis())
        .unwrap_or(0)
}

/// Maps REST [`AuthConfigResponse`] to [`AuthConfigDto`].
#[must_use]
pub(super) const fn map_auth_config(resp: &AuthConfigResponse) -> AuthConfigDto {
    AuthConfigDto {
        allow_public_signup: resp.allow_public_signup,
        max_attachment_bytes: resp.max_attachment_bytes,
        max_text_bytes: resp.max_text_bytes,
    }
}

/// Maps REST [`UserProfileResponse`] to [`UserProfileDto`].
#[must_use]
pub(super) fn map_user_profile(resp: UserProfileResponse) -> UserProfileDto {
    UserProfileDto {
        id: resp.id,
        username: resp.username,
        display_name: resp.display_name,
        email: resp.email,
        avatar_media_id: resp.avatar_media_id,
    }
}

/// Maps REST [`AuthSessionResponse`] to [`AuthSessionDto`].
#[must_use]
pub(super) fn map_auth_session(resp: AuthSessionResponse) -> AuthSessionDto {
    AuthSessionDto {
        user: map_user_profile(resp.user),
        device_id: resp.device_id,
    }
}

/// Maps REST [`DeviceInfoResponse`] to [`DeviceDto`].
#[must_use]
pub(super) fn map_device(resp: DeviceInfoResponse) -> DeviceDto {
    DeviceDto {
        device_id: resp.device_id,
        device_name: resp.device_name,
        platform: ClientPlatform::from_wire_str(&resp.platform),
        app_version: resp.app_version,
        last_seen_at_ms: parse_rfc3339_ms(&resp.last_seen_at),
        is_current: resp.is_current,
    }
}

/// Maps REST [`BlockedUserResponse`] to [`BlockedUserDto`].
#[must_use]
pub(super) fn map_blocked_user(resp: BlockedUserResponse) -> BlockedUserDto {
    BlockedUserDto {
        user_id: resp.user_id,
        username: resp.username,
        display_name: resp.display_name,
        blocked_at_ms: parse_rfc3339_ms(&resp.blocked_at),
    }
}

/// Maps REST [`InviteResponse`] to [`InviteDto`].
#[must_use]
pub(super) fn map_invite(resp: InviteResponse, fallback_type: InviteTypeDto) -> InviteDto {
    let invite_type = resp
        .invite_type
        .as_deref()
        .map_or(fallback_type, InviteTypeDto::from_wire_str);
    InviteDto {
        code: resp.code,
        invite_type,
        conversation_id: resp.conversation_id,
        expires_at_ms: parse_rfc3339_ms(&resp.expires_at),
    }
}

/// Maps local `SQLite` [`ConversationRow`] to [`ConversationSummaryDto`].
#[must_use]
pub(super) fn map_conversation_row(row: ConversationRow) -> ConversationSummaryDto {
    ConversationSummaryDto {
        id: row.id,
        is_group: row.conv_type.eq_ignore_ascii_case("GROUP"),
        title: row.title.unwrap_or_default(),
        unread_count: u32::try_from(row.unread_count.max(0)).unwrap_or(u32::MAX),
        last_message_at_ms: row.last_message_at_ms,
        avatar_media_id: row.avatar_media_id,
        my_role: Some(MemberRoleDto::from_wire_str(&row.my_role)),
        last_message_preview: row.last_message_preview,
        current_epoch: u32::try_from(row.current_epoch.max(1)).unwrap_or(1),
        server_head_seq: u64::try_from(row.server_head_seq.max(0)).unwrap_or(0),
        last_read_seq_id: u64::try_from(row.last_read_seq_id.max(0)).unwrap_or(0),
    }
}

/// Maps REST [`ConversationSummaryResponse`] to [`ConversationSummaryDto`].
#[must_use]
pub(super) fn map_conversation_summary_resp(
    resp: ConversationSummaryResponse,
) -> ConversationSummaryDto {
    ConversationSummaryDto {
        id: resp.id,
        is_group: resp.conv_type.eq_ignore_ascii_case("GROUP"),
        title: resp.title.unwrap_or_default(),
        unread_count: resp.unread_count.unwrap_or(0),
        last_message_at_ms: None,
        avatar_media_id: resp.avatar_media_id,
        my_role: resp.my_role.as_deref().map(MemberRoleDto::from_wire_str),
        last_message_preview: None,
        current_epoch: resp.timeline_epoch.unwrap_or(1),
        server_head_seq: resp.head_seq_id.unwrap_or(0),
        last_read_seq_id: resp.last_read_seq_id.unwrap_or(0),
    }
}

/// Builds a `SQLite` [`ConversationRow`] from a REST [`ConversationSummaryResponse`].
#[must_use]
pub(super) fn summary_resp_to_row(
    resp: &ConversationSummaryResponse,
    now_ms: i64,
) -> ConversationRow {
    let role = resp
        .my_role
        .as_deref()
        .map_or("MEMBER", |r| MemberRoleDto::from_wire_str(r).as_wire_str());
    ConversationRow {
        id: resp.id.clone(),
        conv_type: if resp.conv_type.eq_ignore_ascii_case("GROUP") {
            "GROUP".to_owned()
        } else {
            "DIRECT".to_owned()
        },
        title: resp.title.clone(),
        avatar_media_id: resp.avatar_media_id.clone(),
        my_role: role.to_owned(),
        current_epoch: i64::from(resp.timeline_epoch.unwrap_or(1)),
        server_head_seq: i64::try_from(resp.head_seq_id.unwrap_or(0)).unwrap_or(i64::MAX),
        last_read_seq_id: i64::try_from(resp.last_read_seq_id.unwrap_or(0)).unwrap_or(i64::MAX),
        unread_count: i64::from(resp.unread_count.unwrap_or(0)),
        muted_until_ms: None,
        last_message_preview: None,
        last_message_at_ms: None,
        updated_at_ms: now_ms,
    }
}

/// Maps REST [`ConversationMemberResponse`] to [`ConversationMemberDto`].
#[must_use]
pub(super) fn map_conversation_member(resp: ConversationMemberResponse) -> ConversationMemberDto {
    let fallback_name = resp.user_id.clone();
    ConversationMemberDto {
        user_id: resp.user_id,
        username: resp.username.unwrap_or_else(|| fallback_name.clone()),
        display_name: resp.display_name.unwrap_or(fallback_name),
        role: MemberRoleDto::from_wire_str(&resp.role),
    }
}

/// Maps REST [`ConversationDetailResponse`] to [`ConversationDetailDto`].
#[must_use]
pub(super) fn map_conversation_detail(resp: ConversationDetailResponse) -> ConversationDetailDto {
    ConversationDetailDto {
        summary: map_conversation_summary_resp(resp.summary),
        members: resp
            .members
            .into_iter()
            .map(map_conversation_member)
            .collect(),
    }
}

/// Maps local `SQLite` [`MessageRow`] to FRB [`MessageDto`].
#[must_use]
pub(super) fn map_message_row(row: MessageRow) -> MessageDto {
    let (msg_type, marker_kind) = match row.msg_type.as_str() {
        "MEDIA" => (MessageTypeDto::Media, None),
        "CALL_EVENT" => (MessageTypeDto::CallEvent, None),
        "SYSTEM_GROUP" => (MessageTypeDto::SystemGroup, None),
        "SYSTEM_SYNC_GAP" => (
            MessageTypeDto::SystemGroup,
            Some(TimelineMarkerKindDto::SyncGapExpired),
        ),
        "SYSTEM_EPOCH_RESET" => (
            MessageTypeDto::SystemGroup,
            Some(TimelineMarkerKindDto::EpochReset),
        ),
        _ => (MessageTypeDto::Text, None),
    };
    let timeline_epoch = u32::try_from(row.timeline_epoch.max(1)).unwrap_or(1);
    let seq_id = row.seq_id.and_then(|s| u64::try_from(s).ok());
    let (media, system_event) = parse_stored_metadata(
        &row.metadata_json,
        &row.conversation_id,
        timeline_epoch,
        seq_id.unwrap_or(0),
    );
    MessageDto {
        local_rowid: row.local_rowid,
        server_msg_id: row.server_msg_id,
        client_msg_id: Some(row.client_msg_id),
        conversation_id: row.conversation_id,
        sender_id: row.sender_id,
        msg_type,
        timeline_epoch,
        seq_id,
        seq_sub_order: u32::try_from(row.seq_sub_order.max(0)).unwrap_or(0),
        body_text: row.body_text,
        media_id: row.media_id,
        media,
        reply_to_msg_id: row.reply_to_msg_id,
        send_status: row.send_status,
        created_at_ms: row.created_at_ms,
        edited_at_ms: row.edited_at_ms,
        revoked_at_ms: row.revoked_at_ms,
        system_event,
        marker_kind,
    }
}

/// Maps local `SQLite` [`FtsSearchHit`] to FRB [`FtsSearchHitDto`].
#[must_use]
pub(super) fn map_fts_hit(hit: FtsSearchHit) -> FtsSearchHitDto {
    FtsSearchHitDto {
        local_rowid: hit.local_rowid,
        conversation_id: hit.conversation_id,
        snippet: hit.snippet_html,
        created_at_ms: hit.created_at_ms,
        server_msg_id: hit.server_msg_id,
        sender_id: Some(hit.sender_id),
    }
}

fn parse_stored_metadata(
    raw_json: &str,
    conversation_id: &str,
    timeline_epoch: u32,
    seq_id: u64,
) -> (Option<MediaMetadataDto>, Option<ConversationEventDto>) {
    let Ok(parsed) = serde_json::from_str::<StoredMetadataJson>(raw_json) else {
        return (None, None);
    };
    let media = parsed.media.map(|m| MediaMetadataDto {
        media_id: m.media_id,
        file_name: m.file_name,
        mime_type: m.mime_type,
        size_bytes: m.size_bytes,
        width: m.width,
        height: m.height,
        has_thumbnail: m.has_thumbnail,
    });
    let system_event = parsed.system_event.map(|s| ConversationEventDto {
        conversation_id: conversation_id.to_owned(),
        event_kind: s.event_kind,
        actor_user_id: s.actor_user_id,
        target_user_id: s.target_user_id,
        new_role: s.new_role.as_deref().map(MemberRoleDto::from_wire_str),
        new_title: s.new_title,
        timeline_epoch,
        seq_id,
    });
    (media, system_event)
}
