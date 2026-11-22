//! Auth, device management, user profile, block list, invite, and safety DTOs for FRB v2.

use std::fmt;

use super::dto::ClientPlatform;

/// Server auth & attachment limit settings (`GET /api/v1/auth/config`, `HRK-G2-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthConfigDto {
    pub allow_public_signup: bool,
    pub max_attachment_bytes: u64,
    pub max_text_bytes: u32,
}

/// Registration input passed from Flutter to [`super::auth::auth_register`].
#[derive(Clone, PartialEq, Eq)]
pub struct RegisterInput {
    pub username: String,
    pub email: String,
    pub password: String,
    pub display_name: String,
    pub invite_code: Option<String>,
}

impl fmt::Debug for RegisterInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisterInput")
            .field("username", &self.username)
            .field("email", &"[REDACTED]")
            .field("password", &"[REDACTED]")
            .field("display_name", &self.display_name)
            .field("has_invite_code", &self.invite_code.is_some())
            .finish()
    }
}

/// Login input passed from Flutter to [`super::auth::auth_login`].
#[derive(Clone, PartialEq, Eq)]
pub struct LoginInput {
    pub identifier: String,
    pub password: String,
}

impl fmt::Debug for LoginInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginInput")
            .field("identifier", &"[REDACTED]")
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// Public user profile DTO returned across auth, profile, and search endpoints.
#[derive(Clone, PartialEq, Eq)]
pub struct UserProfileDto {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub avatar_media_id: Option<String>,
}

impl fmt::Debug for UserProfileDto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserProfileDto")
            .field("id", &self.id)
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("email", &self.email.as_ref().map(|_| "[REDACTED]"))
            .field("avatar_media_id", &self.avatar_media_id)
            .finish()
    }
}

/// Authenticated session metadata returned by login/register (tokens remain inside `core-sdk`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthSessionDto {
    pub user: UserProfileDto,
    pub device_id: String,
}

/// Active device metadata returned by [`super::auth::list_devices`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceDto {
    pub device_id: String,
    pub device_name: String,
    pub platform: ClientPlatform,
    pub app_version: String,
    pub last_seen_at_ms: i64,
    pub is_current: bool,
}

/// Blocked user entry returned by [`super::contacts::list_blocked_users`] (`G1-D3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedUserDto {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub blocked_at_ms: i64,
}

/// Invite link purpose (`DIRECT_CONTACT` vs. `GROUP_JOIN`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InviteTypeDto {
    DirectContact,
    GroupJoin,
}

impl InviteTypeDto {
    /// Returns the REST wire enum string.
    #[must_use]
    pub(crate) const fn as_wire_str(self) -> &'static str {
        match self {
            Self::DirectContact => "DIRECT_CONTACT",
            Self::GroupJoin => "GROUP_JOIN",
        }
    }

    /// Parses a wire invite type string.
    #[must_use]
    pub(crate) fn from_wire_str(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("GROUP_JOIN") {
            Self::GroupJoin
        } else {
            Self::DirectContact
        }
    }
}

/// Input payload for [`super::contacts::create_invite`] (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateInviteInput {
    pub invite_type: InviteTypeDto,
    pub conversation_id: Option<String>,
    pub max_uses: Option<u32>,
    pub expires_in_hours: u32,
}

/// Created invite link metadata returned by [`super::contacts::create_invite`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteDto {
    pub code: String,
    pub invite_type: InviteTypeDto,
    pub conversation_id: Option<String>,
    pub expires_at_ms: i64,
}

/// Input payload for [`super::contacts::report_abuse`] (Phase 2 Store Safety, `US-006`).
#[derive(Clone, PartialEq, Eq)]
pub struct AbuseReportInput {
    pub target_user_id: Option<String>,
    pub conversation_id: Option<String>,
    pub message_id: Option<String>,
    pub reason_code: String,
    pub details: Option<String>,
}

impl fmt::Debug for AbuseReportInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AbuseReportInput")
            .field("target_user_id", &self.target_user_id)
            .field("conversation_id", &self.conversation_id)
            .field("message_id", &self.message_id)
            .field("reason_code", &self.reason_code)
            .field("has_details", &self.details.is_some())
            .finish()
    }
}
