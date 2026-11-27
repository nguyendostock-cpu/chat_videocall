//! Pure internal mappers for conversations, members, messages, and `FTS5` hits.

use serde::Deserialize;

use crate::storage::{ConversationRow, FtsSearchHit, MessageRow};
use crate::transport::{
    ConversationDetailResponse, ConversationMemberResponse, ConversationSummaryResponse,
};

use super::dto::TimelineMarkerKindDto;
use super::dto_chat::{
    ConversationDetailDto, ConversationEventDto, ConversationMemberDto, ConversationSummaryDto,
    FtsSearchHitDto, MediaMetadataDto, MemberRoleDto, MessageDto, MessageTypeDto,
};
use super::mappers::parse_rfc3339_ms;

#[derive(Debug, Deserialize)]
struct StoredMetadataJson {
    #[serde(default)]
    media: Option<StoredMediaMetadata>,
    #[serde(default)]
    system_event: Option<StoredSystemEvent>,
    #[serde(default)]
    e2ee_desync: bool,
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

fn parse_opt_rfc3339_ms(raw: Option<&str>) -> Option<i64> {
    raw.map(parse_rfc3339_ms).filter(|&ms| ms > 0)
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// Maps REST [`ConversationSummaryResponse`] to [`ConversationSummaryDto`].
#[must_use]
pub(super) fn map_conversation_summary_resp(
    resp: ConversationSummaryResponse,
) -> ConversationSummaryDto {
    let last_message_at_ms = parse_opt_rfc3339_ms(
        resp.last_message_at
            .as_deref()
            .or(resp.created_at.as_deref()),
    );
    ConversationSummaryDto {
        id: resp.id,
        is_group: resp.conv_type.eq_ignore_ascii_case("GROUP"),
        title: resp.title.unwrap_or_default(),
        unread_count: resp.unread_count.unwrap_or(0),
        last_message_at_ms,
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
    merge_remote_summary_row(None, resp, None, None, now_ms)
}

struct MergedConvFields {
    existing_title: Option<String>,
    existing_avatar: Option<String>,
    existing_role: Option<String>,
    current_epoch: i64,
    server_head_seq: i64,
    last_read_seq_id: i64,
    unread_count: i64,
    muted_until_ms: Option<i64>,
    last_message_preview: Option<String>,
    last_message_at_ms: Option<i64>,
}

fn extract_merged_fields(
    existing: Option<ConversationRow>,
    resp: &ConversationSummaryResponse,
    remote_ts: Option<i64>,
) -> MergedConvFields {
    let remote_epoch = i64::from(resp.timeline_epoch.unwrap_or(1).max(1));
    let remote_head = i64::try_from(resp.head_seq_id.unwrap_or(0)).unwrap_or(i64::MAX);
    let remote_last_read = i64::try_from(resp.last_read_seq_id.unwrap_or(0)).unwrap_or(i64::MAX);

    let Some(prev) = existing else {
        return MergedConvFields {
            existing_title: None,
            existing_avatar: None,
            existing_role: None,
            current_epoch: remote_epoch,
            server_head_seq: remote_head,
            last_read_seq_id: remote_last_read,
            unread_count: i64::from(resp.unread_count.unwrap_or(0)),
            muted_until_ms: None,
            last_message_preview: None,
            last_message_at_ms: remote_ts,
        };
    };

    let current_epoch = prev.current_epoch.max(remote_epoch);
    let (server_head_seq, last_read_seq_id) = if remote_epoch > prev.current_epoch {
        (remote_head, remote_last_read)
    } else {
        (
            prev.server_head_seq.max(remote_head),
            prev.last_read_seq_id.max(remote_last_read),
        )
    };
    let last_message_at_ms = match (prev.last_message_at_ms, remote_ts) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    MergedConvFields {
        existing_title: non_empty_trimmed(prev.title.as_deref()),
        existing_avatar: prev.avatar_media_id,
        existing_role: Some(prev.my_role),
        current_epoch,
        server_head_seq,
        last_read_seq_id,
        unread_count: resp.unread_count.map_or(prev.unread_count, i64::from),
        muted_until_ms: prev.muted_until_ms,
        last_message_preview: prev.last_message_preview,
        last_message_at_ms,
    }
}

/// Merges a server [`ConversationSummaryResponse`] into an existing local [`ConversationRow`]
/// without clobbering `last_message_preview`, local `unread_count`, or `muted_until_ms`.
#[must_use]
pub(super) fn merge_remote_summary_row(
    existing: Option<ConversationRow>,
    resp: &ConversationSummaryResponse,
    fallback_title: Option<&str>,
    fallback_avatar: Option<&str>,
    now_ms: i64,
) -> ConversationRow {
    let conv_type = if resp.conv_type.eq_ignore_ascii_case("GROUP") {
        "GROUP".to_owned()
    } else {
        "DIRECT".to_owned()
    };
    let remote_ts = parse_opt_rfc3339_ms(
        resp.last_message_at
            .as_deref()
            .or(resp.created_at.as_deref()),
    );
    let merged = extract_merged_fields(existing, resp, remote_ts);
    let role = resp
        .my_role
        .as_deref()
        .map(|r| MemberRoleDto::from_wire_str(r).as_wire_str().to_owned())
        .or(merged.existing_role)
        .unwrap_or_else(|| "MEMBER".to_owned());
    let title = non_empty_trimmed(resp.title.as_deref())
        .or_else(|| non_empty_trimmed(fallback_title))
        .or(merged.existing_title);
    let avatar_media_id = resp
        .avatar_media_id
        .clone()
        .or_else(|| non_empty_trimmed(fallback_avatar))
        .or(merged.existing_avatar);

    ConversationRow {
        id: resp.id.clone(),
        conv_type,
        title,
        avatar_media_id,
        my_role: role,
        current_epoch: merged.current_epoch,
        server_head_seq: merged.server_head_seq,
        last_read_seq_id: merged.last_read_seq_id,
        unread_count: merged.unread_count,
        muted_until_ms: merged.muted_until_ms,
        last_message_preview: merged.last_message_preview,
        last_message_at_ms: merged.last_message_at_ms,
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
    let (mut media, system_event, meta_desync) = parse_stored_metadata(
        &row.metadata_json,
        &row.conversation_id,
        timeline_epoch,
        seq_id.unwrap_or(0),
    );
    let is_desync =
        (meta_desync || row.send_status == "E2EE_DESYNC") && row.revoked_at_ms.is_none();
    let (body_text, media_id, send_status) = if is_desync {
        media = None;
        (None, None, "E2EE_DESYNC".to_owned())
    } else {
        (row.body_text, row.media_id, row.send_status)
    };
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
        body_text,
        media_id,
        media,
        reply_to_msg_id: row.reply_to_msg_id,
        send_status,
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
) -> (Option<MediaMetadataDto>, Option<ConversationEventDto>, bool) {
    let Ok(parsed) = serde_json::from_str::<StoredMetadataJson>(raw_json) else {
        return (None, None, false);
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
    (media, system_event, parsed.e2ee_desync)
}
