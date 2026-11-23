//! Profile, username search, user blocking (`G1-D3`), invite links, and abuse reporting FRB v2 APIs.

use std::path::PathBuf;

use chrono::Utc;

use crate::media::UploadMediaParams;
use crate::storage::ConversationRow;
use crate::transport::{
    CreateInviteRequest, MediaUsageScope, ReportAbuseRequest, UpdateMyProfileRequest,
};

use super::dto::CoreEvent;
use super::dto_auth::{
    AbuseReportInput, BlockedUserDto, CreateInviteInput, InviteDto, UserProfileDto,
};
use super::dto_chat::{ConversationSummaryDto, MemberRoleDto};
use super::error::CoreError;
use super::mappers::{map_blocked_user, map_conversation_row, map_invite, map_user_profile};
use super::runtime::{get_runtime, publish_event};

const DEFAULT_USER_SEARCH_LIMIT: u32 = 20;

/// Fetches the authenticated user's profile (`GET /api/v1/users/me`, `HRK-G2-03`).
pub async fn get_my_profile() -> Result<UserProfileDto, CoreError> {
    let rt = get_runtime()?;
    let resp = rt.http().get_my_profile().await?;
    Ok(map_user_profile(resp))
}

/// Updates display name and/or uploads a local avatar file via `usage_scope="AVATAR"` (`HRK-G2-03`).
pub async fn update_my_profile(
    display_name: Option<String>,
    avatar_file_path: Option<String>,
) -> Result<UserProfileDto, CoreError> {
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
                conversation_id: None,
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

    let req = UpdateMyProfileRequest {
        display_name,
        avatar_media_id,
    };
    let resp = rt.http().update_my_profile(&req).await?;
    Ok(map_user_profile(resp))
}

/// Searches users by username prefix/exact query (respecting `user_blocks` on server).
pub async fn search_users(username_query: String) -> Result<Vec<UserProfileDto>, CoreError> {
    if username_query.trim().is_empty() {
        return Ok(Vec::new());
    }
    let rt = get_runtime()?;
    let resp = rt
        .http()
        .search_users(username_query.trim(), DEFAULT_USER_SEARCH_LIMIT)
        .await?;
    Ok(resp.users.into_iter().map(map_user_profile).collect())
}

/// Lists all users currently blocked by the authenticated user (`G1-D3`, `HRK-G2-03`).
pub async fn list_blocked_users() -> Result<Vec<BlockedUserDto>, CoreError> {
    let rt = get_runtime()?;
    let resp = rt.http().list_blocked_users().await?;
    Ok(resp
        .blocked_users
        .into_iter()
        .map(map_blocked_user)
        .collect())
}

/// Blocks a user from 1-1 messaging and incoming call pushes (`G1-D3`).
pub async fn block_user(user_id: String) -> Result<(), CoreError> {
    if user_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    rt.http().block_user(&user_id).await?;
    Ok(())
}

/// Unblocks a previously blocked user (`G1-D3`).
pub async fn unblock_user(user_id: String) -> Result<(), CoreError> {
    if user_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    rt.http().unblock_user(&user_id).await?;
    Ok(())
}

/// Creates a direct-contact or group-join invite link (`HRK-G2-03`).
pub async fn create_invite(req: CreateInviteInput) -> Result<InviteDto, CoreError> {
    if req.expires_in_hours == 0 {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let http_req = CreateInviteRequest {
        invite_type: req.invite_type.as_wire_str().to_owned(),
        conversation_id: req.conversation_id,
        max_uses: req.max_uses,
        expires_in_hours: req.expires_in_hours,
    };
    let resp = rt.http().create_invite(&http_req).await?;
    Ok(map_invite(resp, req.invite_type))
}

/// Redeems an invite code, persists the resulting conversation in local `SQLite`, and returns it.
pub async fn redeem_invite(code: String) -> Result<ConversationSummaryDto, CoreError> {
    if code.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let redeemed = rt.http().redeem_invite(code.trim()).await?;
    let now_ms = Utc::now().timestamp_millis();
    let conv_type = if redeemed.conv_type.eq_ignore_ascii_case("GROUP") {
        "GROUP".to_owned()
    } else {
        "DIRECT".to_owned()
    };
    let row = ConversationRow {
        id: redeemed.conversation_id,
        conv_type,
        title: None,
        avatar_media_id: None,
        my_role: MemberRoleDto::Member.as_wire_str().to_owned(),
        current_epoch: 1,
        server_head_seq: 0,
        last_read_seq_id: 0,
        unread_count: 0,
        muted_until_ms: None,
        last_message_preview: None,
        last_message_at_ms: Some(now_ms),
        updated_at_ms: now_ms,
    };
    rt.storage()
        .writer()
        .upsert_conversation(row.clone())
        .await?;
    let dto = map_conversation_row(row);
    publish_event(CoreEvent::ConversationUpserted {
        conversation: dto.clone(),
    });
    Ok(dto)
}

/// Submits an abuse/harassment report (`POST /api/v1/reports`, Store Safety `US-006`).
pub async fn report_abuse(req: AbuseReportInput) -> Result<String, CoreError> {
    if req.reason_code.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let http_req = ReportAbuseRequest {
        target_user_id: req.target_user_id,
        conversation_id: req.conversation_id,
        message_id: req.message_id,
        reason_code: req.reason_code,
        details: req.details,
    };
    let resp = rt.http().report_abuse(&http_req).await?;
    Ok(resp.report_id)
}
