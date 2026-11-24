//! `PostgreSQL` and in-memory authorization for SFU call tokens & `media_region_endpoints` loader.

use std::collections::{HashMap, HashSet};
use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgPool;
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_sfu_node::region::{RegionEndpoint, RegionHealthStatus};
use chat_sync_engine::map_sqlx_error;

use super::types::CallMembershipInfo;

/// SQL: Verify `(conversation_id, user_id)` exists in `conversation_members` and fetch E2EE/SFrame state.
pub const SQL_CHECK_CALL_CONVERSATION_MEMBER: &str = "\
SELECT c.conv_type, \
       COALESCE(e.e2ee_enabled, FALSE) OR COALESCE(e.sframe_enabled, FALSE) \
FROM conversation_members cm \
INNER JOIN conversations c ON c.id = cm.conversation_id \
LEFT JOIN conversation_e2ee_state e ON e.conversation_id = cm.conversation_id \
WHERE cm.conversation_id = $1 AND cm.user_id = $2";

const SQL_SELECT_MEDIA_REGION_ENDPOINTS: &str = "\
SELECT region_code, display_name, sfu_signaling_endpoint, turn_urls_json, \
       priority_weight, health_status, cpu_core_pct, active_rooms, last_heartbeat_at \
FROM media_region_endpoints \
ORDER BY priority_weight ASC, region_code ASC";

type MediaRegionRow = (
    String,
    String,
    String,
    Value,
    i16,
    String,
    i16,
    i32,
    DateTime<Utc>,
);

/// Repository port verifying `conversation_members` authorization before minting SFU join tokens.
#[async_trait]
pub trait CallMembershipChecker: Send + Sync + fmt::Debug {
    /// Returns [`CallMembershipInfo`] if `user_id` is a current member of `conversation_id`,
    /// or `AppError::Forbidden` (`403 FORBIDDEN`) otherwise.
    async fn verify_conversation_member(
        &self,
        user_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<CallMembershipInfo, AppError>;
}

/// PostgreSQL-backed [`CallMembershipChecker`] using runtime `sqlx::query_as` (`SQLX_OFFLINE`-safe).
#[derive(Debug, Clone)]
pub struct PgCallMembershipChecker {
    pool: PgPool,
}

impl PgCallMembershipChecker {
    /// Creates a new `PostgreSQL` call membership checker.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl CallMembershipChecker for PgCallMembershipChecker {
    async fn verify_conversation_member(
        &self,
        user_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<CallMembershipInfo, AppError> {
        let row: Option<(String, bool)> = sqlx::query_as(SQL_CHECK_CALL_CONVERSATION_MEMBER)
            .bind(conversation_id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_error)?;

        let Some((conv_type, sframe_required)) = row else {
            return Err(AppError::Forbidden);
        };
        Ok(CallMembershipInfo {
            conversation_id,
            conv_type,
            sframe_required,
        })
    }
}

/// Loads all configured Geo-SFU / TURN endpoints from `media_region_endpoints` (`US-044`).
pub async fn load_media_region_endpoints(pool: &PgPool) -> Result<Vec<RegionEndpoint>, AppError> {
    let rows: Vec<MediaRegionRow> = sqlx::query_as(SQL_SELECT_MEDIA_REGION_ENDPOINTS)
        .fetch_all(pool)
        .await
        .map_err(map_sqlx_error)?;

    Ok(rows
        .into_iter()
        .map(
            |(
                region_code,
                display_name,
                sfu_signaling_endpoint,
                turn_urls_json,
                priority_weight,
                health_status,
                cpu_core_pct,
                active_rooms,
                last_heartbeat_at,
            )| {
                let turn_urls = turn_urls_json
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                RegionEndpoint {
                    region_code,
                    display_name,
                    sfu_signaling_endpoint,
                    turn_urls,
                    priority_weight: u16::try_from(priority_weight.max(1)).unwrap_or(100),
                    rtt_ms: u32::try_from(priority_weight.max(1)).unwrap_or(100),
                    health_status: parse_health_status(&health_status),
                    cpu_core_pct: u8::try_from(cpu_core_pct.clamp(0, 100)).unwrap_or(0),
                    active_rooms: u32::try_from(active_rooms.max(0)).unwrap_or(0),
                    last_heartbeat_unix_secs: last_heartbeat_at.timestamp(),
                    consecutive_failures: 0,
                }
            },
        )
        .collect())
}

fn parse_health_status(raw: &str) -> RegionHealthStatus {
    match raw {
        "DEGRADED" => RegionHealthStatus::Degraded,
        "UNHEALTHY" => RegionHealthStatus::Unhealthy,
        "DRAINING" => RegionHealthStatus::Draining,
        _ => RegionHealthStatus::Healthy,
    }
}

/// Deterministic in-memory [`CallMembershipChecker`] for unit tests.
#[derive(Debug, Default)]
pub struct InMemoryCallMembershipChecker {
    members: Mutex<HashMap<(Uuid, Uuid), String>>,
    sframe_conversations: Mutex<HashSet<Uuid>>,
}

impl InMemoryCallMembershipChecker {
    /// Creates an empty in-memory call membership checker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `(conversation_id, user_id)` with conversation type (`"DIRECT"` or `"GROUP"`).
    pub async fn add_member(&self, conversation_id: Uuid, user_id: Uuid, conv_type: &str) {
        self.members
            .lock()
            .await
            .insert((conversation_id, user_id), conv_type.to_owned());
    }

    /// Marks `conversation_id` as requiring `SFrame` E2EE media encryption.
    pub async fn set_sframe_required(&self, conversation_id: Uuid, required: bool) {
        let mut guard = self.sframe_conversations.lock().await;
        if required {
            guard.insert(conversation_id);
        } else {
            guard.remove(&conversation_id);
        }
    }
}

#[async_trait]
impl CallMembershipChecker for InMemoryCallMembershipChecker {
    async fn verify_conversation_member(
        &self,
        user_id: Uuid,
        conversation_id: Uuid,
    ) -> Result<CallMembershipInfo, AppError> {
        let conv_type = self
            .members
            .lock()
            .await
            .get(&(conversation_id, user_id))
            .cloned()
            .ok_or(AppError::Forbidden)?;
        let sframe_required = self
            .sframe_conversations
            .lock()
            .await
            .contains(&conversation_id);

        Ok(CallMembershipInfo {
            conversation_id,
            conv_type,
            sframe_required,
        })
    }
}
