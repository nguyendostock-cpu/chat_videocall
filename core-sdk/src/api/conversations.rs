//! Local-first conversation list and Group RBAC management FRB v2 APIs (`US-004`, `HRK-G2-03`).

use std::path::PathBuf;

use chrono::Utc;
use uuid::Uuid;

use crate::media::UploadMediaParams;
use crate::storage::ConversationMemberRow;
use crate::transport::{CreateConversationRequest, MediaUsageScope, UpdateConversationRequest};

use super::dto::CoreEvent;
use super::dto_chat::{
    ConversationDetailDto, ConversationSummaryDto, CreateConversationInput, MemberRoleDto,
};
use super::error::CoreError;
use super::mappers::{
    map_conversation_detail, map_conversation_row, map_conversation_summary_resp,
    summary_resp_to_row,
};
use super::runtime::{get_runtime, publish_event};

const MAX_CONVERSATION_PAGE_LIMIT: u32 = 200;

/// Lists local `SQLite` conversations ordered by recent activity (`0 ms` cold-start read).
pub async fn list_conversations(
    limit: u32,
    before_ms: Option<i64>,
) -> Result<Vec<ConversationSummaryDto>, CoreError> {
    let rt = get_runtime()?;
    let clamped = limit.clamp(1, MAX_CONVERSATION_PAGE_LIMIT);
    let rows = rt
        .storage()
        .reader()
        .list_conversations(clamped, before_ms)
        .await?;
    Ok(rows.into_iter().map(map_conversation_row).collect())
}

/// Creates a 1-1 or group conversation on the server and caches it locally in `SQLite`.
pub async fn create_conversation(
    req: CreateConversationInput,
) -> Result<ConversationSummaryDto, CoreError> {
    if req.member_user_ids.is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let http_req = CreateConversationRequest {
        conv_type: if req.is_group {
            "GROUP".to_owned()
        } else {
            "DIRECT".to_owned()
        },
        title: req.title,
        member_user_ids: req.member_user_ids,
    };
    let idempotency_key = Uuid::now_v7().to_string();
    let resp = rt
        .http()
        .create_conversation(&http_req, &idempotency_key)
        .await?;
    let now_ms = Utc::now().timestamp_millis();
    rt.storage()
        .writer()
        .upsert_conversation(summary_resp_to_row(&resp, now_ms))
        .await?;
    let dto = map_conversation_summary_resp(resp);
    publish_event(CoreEvent::ConversationUpserted {
        conversation: dto.clone(),
    });
    Ok(dto)
}

/// Fetches full conversation summary & RBAC member roster from server and refreshes local cache.
pub async fn get_conversation_details(conv_id: String) -> Result<ConversationDetailDto, CoreError> {
    if conv_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let resp = rt.http().get_conversation_details(&conv_id).await?;
    let now_ms = Utc::now().timestamp_millis();
    rt.storage()
        .writer()
        .upsert_conversation(summary_resp_to_row(&resp.summary, now_ms))
        .await?;
    for member in &resp.members {
        rt.storage()
            .writer()
            .upsert_conversation_member(ConversationMemberRow {
                conversation_id: resp.summary.id.clone(),
                user_id: member.user_id.clone(),
                role: MemberRoleDto::from_wire_str(&member.role)
                    .as_wire_str()
                    .to_owned(),
                joined_at_ms: now_ms,
            })
            .await?;
    }
    Ok(map_conversation_detail(resp))
}

/// Updates group title and/or uploads a new group avatar via `usage_scope="AVATAR"` (`HRK-G2-03`).
pub async fn update_conversation(
    conv_id: String,
    title: Option<String>,
    avatar_file_path: Option<String>,
) -> Result<ConversationSummaryDto, CoreError> {
    if conv_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let now_ms = Utc::now().timestamp_millis();
    let avatar_media_id = if let Some(path_str) = avatar_file_path {
        if path_str.trim().is_empty() {
            return Err(CoreError::invalid_input("error.common.invalid_input"));
        }
        let uploaded = rt
            .media()
            .upload_media_file(UploadMediaParams {
                usage_scope: MediaUsageScope::Avatar,
                conversation_id: Some(conv_id.clone()),
                local_file_path: PathBuf::from(path_str),
                media_kind: "IMAGE".to_owned(),
                generate_thumbnail: false,
                now_ms,
            })
            .await?;
        Some(uploaded.media_id)
    } else {
        None
    };

    let req = UpdateConversationRequest {
        title,
        avatar_media_id,
    };
    let resp = rt.http().update_conversation(&conv_id, &req).await?;
    rt.storage()
        .writer()
        .upsert_conversation(summary_resp_to_row(&resp, now_ms))
        .await?;
    let dto = map_conversation_summary_resp(resp);
    publish_event(CoreEvent::ConversationUpserted {
        conversation: dto.clone(),
    });
    Ok(dto)
}

/// Adds members to a group conversation (`OWNER`/`ADMIN` RBAC) and updates local cache (`HRK-G2-03`).
pub async fn add_conversation_members(
    conv_id: String,
    user_ids: Vec<String>,
) -> Result<ConversationDetailDto, CoreError> {
    if conv_id.trim().is_empty() || user_ids.is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let resp = rt
        .http()
        .add_conversation_members(&conv_id, user_ids)
        .await?;
    let now_ms = Utc::now().timestamp_millis();
    for member in &resp.members {
        rt.storage()
            .writer()
            .upsert_conversation_member(ConversationMemberRow {
                conversation_id: conv_id.clone(),
                user_id: member.user_id.clone(),
                role: MemberRoleDto::from_wire_str(&member.role)
                    .as_wire_str()
                    .to_owned(),
                joined_at_ms: now_ms,
            })
            .await?;
    }
    publish_event(CoreEvent::ConversationMembersChanged {
        conversation_id: conv_id,
    });
    Ok(map_conversation_detail(resp))
}

/// Updates a group member's RBAC role (`OWNER` only; atomic owner transfer supported).
pub async fn update_member_role(
    conv_id: String,
    user_id: String,
    role: MemberRoleDto,
) -> Result<(), CoreError> {
    if conv_id.trim().is_empty() || user_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    rt.http()
        .update_member_role(&conv_id, &user_id, role.as_wire_str())
        .await?;
    rt.storage()
        .writer()
        .upsert_conversation_member(ConversationMemberRow {
            conversation_id: conv_id.clone(),
            user_id,
            role: role.as_wire_str().to_owned(),
            joined_at_ms: Utc::now().timestamp_millis(),
        })
        .await?;
    publish_event(CoreEvent::ConversationMembersChanged {
        conversation_id: conv_id,
    });
    Ok(())
}

/// Removes a member or leaves a group (requiring `successor_id` when `OWNER` leaves a non-empty group).
pub async fn remove_member(
    conv_id: String,
    user_id: String,
    successor_id: Option<String>,
) -> Result<(), CoreError> {
    if conv_id.trim().is_empty() || user_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    rt.http()
        .remove_member(&conv_id, &user_id, successor_id.as_deref())
        .await?;

    let is_self = rt
        .current_user_id()
        .as_deref()
        .is_some_and(|me| me == user_id);
    if is_self {
        rt.storage().writer().delete_conversation(&conv_id).await?;
        publish_event(CoreEvent::ConversationRemoved {
            conversation_id: conv_id,
        });
    } else {
        rt.storage()
            .writer()
            .remove_conversation_member(&conv_id, &user_id)
            .await?;
        publish_event(CoreEvent::ConversationMembersChanged {
            conversation_id: conv_id,
        });
    }
    Ok(())
}
