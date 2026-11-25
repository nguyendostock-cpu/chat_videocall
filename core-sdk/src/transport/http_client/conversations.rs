//! Conversation and Group RBAC REST endpoints & DTOs (`HRK-G2-03`).

use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::transport::TransportError;

use super::HttpClient;

/// Conversation summary returned by REST endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationSummaryResponse {
    pub id: String,
    pub conv_type: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub avatar_media_id: Option<String>,
    #[serde(default)]
    pub my_role: Option<String>,
    #[serde(default)]
    pub timeline_epoch: Option<u32>,
    #[serde(default)]
    pub head_seq_id: Option<u64>,
    #[serde(default)]
    pub last_read_seq_id: Option<u64>,
    #[serde(default)]
    pub unread_count: Option<u32>,
    #[serde(default)]
    pub last_message_at: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
}

/// `GET /api/v1/conversations`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ListConversationsResponse {
    pub conversations: Vec<ConversationSummaryResponse>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

/// `POST /api/v1/conversations`.
#[derive(Debug, Clone, Serialize)]
pub struct CreateConversationRequest {
    pub conv_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub member_user_ids: Vec<String>,
}

/// Member item returned inside `GET /api/v1/conversations/{id}` (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationMemberResponse {
    pub user_id: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub avatar_media_id: Option<String>,
    pub role: String,
}

/// `GET /api/v1/conversations/{id}` and `POST /api/v1/conversations/{id}/members` (`HRK-G2-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationDetailResponse {
    #[serde(flatten)]
    pub summary: ConversationSummaryResponse,
    #[serde(default)]
    pub members: Vec<ConversationMemberResponse>,
}

/// `PATCH /api/v1/conversations/{id}` (`HRK-G2-03`).
#[derive(Debug, Clone, Serialize)]
pub struct UpdateConversationRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_media_id: Option<String>,
}

/// `POST /api/v1/conversations/{id}/members` (`HRK-G2-03`).
#[derive(Debug, Clone, Serialize)]
pub struct AddMembersRequest {
    pub user_ids: Vec<String>,
}

/// `PATCH /api/v1/conversations/{id}/members/{user_id}`.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateMemberRoleRequest {
    pub role: String,
}

impl HttpClient {
    /// `GET /api/v1/conversations?cursor=<ts>&limit=<n>`.
    pub async fn list_conversations_remote(
        &self,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<ListConversationsResponse, TransportError> {
        let mut url = self.build_url("/api/v1/conversations")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(c) = cursor {
                pairs.append_pair("cursor", c);
            }
            pairs.append_pair("limit", &limit.to_string());
        }
        self.send_json_authed_url(Method::GET, url, Option::<&()>::None, None)
            .await
    }

    /// `POST /api/v1/conversations` (with mandatory `Idempotency-Key`).
    pub async fn create_conversation(
        &self,
        req: &CreateConversationRequest,
        idempotency_key: &str,
    ) -> Result<ConversationSummaryResponse, TransportError> {
        self.send_json_authed(
            Method::POST,
            "/api/v1/conversations",
            Some(req),
            Some(idempotency_key),
        )
        .await
    }

    /// `GET /api/v1/conversations/{conversation_id}` (`HRK-G2-03`).
    pub async fn get_conversation_details(
        &self,
        conversation_id: &str,
    ) -> Result<ConversationDetailResponse, TransportError> {
        let path = format!("/api/v1/conversations/{conversation_id}");
        self.send_json_authed(Method::GET, &path, Option::<&()>::None, None)
            .await
    }

    /// `PATCH /api/v1/conversations/{conversation_id}` (`HRK-G2-03`).
    pub async fn update_conversation(
        &self,
        conversation_id: &str,
        req: &UpdateConversationRequest,
    ) -> Result<ConversationSummaryResponse, TransportError> {
        let path = format!("/api/v1/conversations/{conversation_id}");
        self.send_json_authed(Method::PATCH, &path, Some(req), None)
            .await
    }

    /// `POST /api/v1/conversations/{conversation_id}/members` (`HRK-G2-03`).
    pub async fn add_conversation_members(
        &self,
        conversation_id: &str,
        user_ids: Vec<String>,
    ) -> Result<ConversationDetailResponse, TransportError> {
        let path = format!("/api/v1/conversations/{conversation_id}/members");
        let req = AddMembersRequest { user_ids };
        self.send_json_authed(Method::POST, &path, Some(&req), None)
            .await
    }

    /// `PATCH /api/v1/conversations/{conversation_id}/members/{user_id}`.
    pub async fn update_member_role(
        &self,
        conversation_id: &str,
        user_id: &str,
        role: &str,
    ) -> Result<(), TransportError> {
        let path = format!("/api/v1/conversations/{conversation_id}/members/{user_id}");
        let req = UpdateMemberRoleRequest {
            role: role.to_owned(),
        };
        self.send_empty_authed(Method::PATCH, &path, Some(&req), None)
            .await
    }

    /// `DELETE /api/v1/conversations/{conversation_id}/members/{user_id}[?successor_user_id=...]`.
    pub async fn remove_member(
        &self,
        conversation_id: &str,
        user_id: &str,
        successor_user_id: Option<&str>,
    ) -> Result<(), TransportError> {
        let path = format!("/api/v1/conversations/{conversation_id}/members/{user_id}");
        let mut url = self.build_url(&path)?;
        if let Some(successor) = successor_user_id {
            url.query_pairs_mut()
                .append_pair("successor_user_id", successor);
        }
        self.send_empty_authed_url(Method::DELETE, url, Option::<&()>::None, None)
            .await
    }
}
