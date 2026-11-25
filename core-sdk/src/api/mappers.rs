//! Pure internal mappers between `storage`/`transport` models and FRB v2 API DTOs.

use chrono::{DateTime, Utc};

use chat_proto::v1 as proto;

use crate::storage::{DeviceMemoryProfile, PageDirection as StoragePageDirection};
use crate::transport::{
    AuthConfigResponse, AuthSessionResponse, BlockedUserResponse, ConnectionState,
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
use super::dto_chat::PageDirectionDto;
pub(super) use super::mappers_chat::{
    map_conversation_detail, map_conversation_row, map_conversation_summary_resp, map_fts_hit,
    map_message_row, merge_remote_summary_row, summary_resp_to_row,
};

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
