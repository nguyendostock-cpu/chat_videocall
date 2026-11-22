//! Profile, user search, block list, and invite REST endpoints & DTOs (`HRK-G2-03`).

use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::transport::TransportError;

use super::HttpClient;

/// `GET /api/v1/users/me`, search results, and auth session user payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserProfileResponse {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub email: Option<String>,
    pub display_name: String,
    #[serde(default)]
    pub avatar_media_id: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
}

/// `PATCH /api/v1/users/me` (`HRK-G2-03`).
#[derive(Debug, Clone, Serialize)]
pub struct UpdateMyProfileRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_media_id: Option<String>,
}

/// `GET /api/v1/users/search`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SearchUsersResponse {
    pub users: Vec<UserProfileResponse>,
}

/// Entry in `GET /api/v1/users/blocks` (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedUserResponse {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub blocked_at: String,
}

/// `GET /api/v1/users/blocks` (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedUsersResponse {
    pub blocked_users: Vec<BlockedUserResponse>,
}

/// `POST /api/v1/users/blocks`.
#[derive(Debug, Clone, Serialize)]
pub struct BlockUserRequest {
    pub blocked_user_id: String,
}

/// `POST /api/v1/invites` (`HRK-G2-03`).
#[derive(Debug, Clone, Serialize)]
pub struct CreateInviteRequest {
    pub invite_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_uses: Option<u32>,
    pub expires_in_hours: u32,
}

/// `POST /api/v1/invites` response (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteResponse {
    pub code: String,
    #[serde(default)]
    pub invite_type: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    pub expires_at: String,
}

/// `POST /api/v1/invites/{code}/redeem` response (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedeemInviteResponse {
    pub conversation_id: String,
    pub conv_type: String,
}

impl HttpClient {
    /// `GET /api/v1/users/me` (`HRK-G2-03`).
    pub async fn get_my_profile(&self) -> Result<UserProfileResponse, TransportError> {
        self.send_json_authed(Method::GET, "/api/v1/users/me", Option::<&()>::None, None)
            .await
    }

    /// `PATCH /api/v1/users/me` (`HRK-G2-03`).
    pub async fn update_my_profile(
        &self,
        req: &UpdateMyProfileRequest,
    ) -> Result<UserProfileResponse, TransportError> {
        self.send_json_authed(Method::PATCH, "/api/v1/users/me", Some(req), None)
            .await
    }

    /// `GET /api/v1/users/search?username=<q>&limit=<n>`.
    pub async fn search_users(
        &self,
        username_query: &str,
        limit: u32,
    ) -> Result<SearchUsersResponse, TransportError> {
        let mut url = self.build_url("/api/v1/users/search")?;
        url.query_pairs_mut()
            .append_pair("username", username_query)
            .append_pair("limit", &limit.to_string());
        self.send_json_authed_url(Method::GET, url, Option::<&()>::None, None)
            .await
    }

    /// `GET /api/v1/users/blocks` (`HRK-G2-03`).
    pub async fn list_blocked_users(&self) -> Result<BlockedUsersResponse, TransportError> {
        self.send_json_authed(
            Method::GET,
            "/api/v1/users/blocks",
            Option::<&()>::None,
            None,
        )
        .await
    }

    /// `POST /api/v1/users/blocks`.
    pub async fn block_user(&self, blocked_user_id: &str) -> Result<(), TransportError> {
        let req = BlockUserRequest {
            blocked_user_id: blocked_user_id.to_owned(),
        };
        self.send_empty_authed(Method::POST, "/api/v1/users/blocks", Some(&req), None)
            .await
    }

    /// `DELETE /api/v1/users/blocks/{blocked_user_id}`.
    pub async fn unblock_user(&self, blocked_user_id: &str) -> Result<(), TransportError> {
        let path = format!("/api/v1/users/blocks/{blocked_user_id}");
        self.send_empty_authed(Method::DELETE, &path, Option::<&()>::None, None)
            .await
    }

    /// `POST /api/v1/invites` (`HRK-G2-03`).
    pub async fn create_invite(
        &self,
        req: &CreateInviteRequest,
    ) -> Result<InviteResponse, TransportError> {
        self.send_json_authed(Method::POST, "/api/v1/invites", Some(req), None)
            .await
    }

    /// `POST /api/v1/invites/{code}/redeem` (`HRK-G2-03`).
    pub async fn redeem_invite(&self, code: &str) -> Result<RedeemInviteResponse, TransportError> {
        let path = format!("/api/v1/invites/{code}/redeem");
        self.send_json_authed(Method::POST, &path, Option::<&()>::None, None)
            .await
    }
}
