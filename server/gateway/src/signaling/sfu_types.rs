//! Phase 3 Make-Before-Break P2P-to-SFU & Group Call SFU domain types (`US-025`, `US-026`, `WP-24`).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use uuid::Uuid;

use chat_common::config::SfuConfig;
use chat_common::error::{AppError, ErrorCode};
use chat_common::security::Redacted;
use chat_proto::v1 as proto;
use chat_sfu_node::{SfuControlAction, SfuMediaBackend, SfuTokenVerifier};

use crate::modules::calls::CallJoinTokenSigner;
use crate::push::CallPushMediaKind;

use super::sfu_repo::SfuInviteChecker;
use super::types::{MAX_CALL_ID_CHARS, parse_call_id};

/// Hard ceiling on SFU room participants (`ADR-009`, `US-025`).
pub const MAX_SFU_ROOM_PARTICIPANTS: usize = 16;
/// Maximum third-party users invited in a single `CallInviteThirdParty` (`2 + 14 = 16`).
pub const MAX_THIRD_PARTY_INVITES: usize = 14;
/// Maximum jitter window (ms) attached to `ReconnectMedia` notifications (`US-025`).
pub const DEFAULT_RECONNECT_MAX_JITTER_MS: u32 = 2_500;
/// Maximum `room_id` string length accepted on wire frames.
pub const MAX_SFU_ROOM_ID_CHARS: usize = 128;
/// Maximum allowed `json_params` byte size on `SfuControlRequest` (`SEC-G3-L02`).
pub const MAX_SFU_JSON_PARAMS_BYTES: usize = 16 * 1024;
/// Non-SDP placeholder marker used on `CallInvite` frames generated for SFU upgrade invites.
pub(super) const UPGRADE_INVITE_SDP_MARKER: &str = "sfu-upgrade-pending";

/// Optional Phase 3 SFU dependencies attached to [`super::CallSignalingManager`].
#[derive(Debug, Clone, Default)]
pub struct SfuUpgradeDeps {
    pub config: Arc<SfuConfig>,
    pub backend: Option<Arc<dyn SfuMediaBackend>>,
    pub token_signer: Option<Arc<CallJoinTokenSigner>>,
    pub token_verifier: Option<Arc<SfuTokenVerifier>>,
    pub invite_checker: Option<Arc<dyn SfuInviteChecker>>,
}

impl SfuUpgradeDeps {
    /// Builds a full Phase 3 SFU dependency bundle.
    #[must_use]
    pub fn new(
        config: Arc<SfuConfig>,
        backend: Arc<dyn SfuMediaBackend>,
        token_signer: Arc<CallJoinTokenSigner>,
        token_verifier: Arc<SfuTokenVerifier>,
        invite_checker: Arc<dyn SfuInviteChecker>,
    ) -> Self {
        Self {
            config,
            backend: Some(backend),
            token_signer: Some(token_signer),
            token_verifier: Some(token_verifier),
            invite_checker: Some(invite_checker),
        }
    }
}

/// Validated `CallInviteThirdParty` frame parsed at the WebSocket boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedInviteThirdParty {
    pub call_id: String,
    pub invite_user_ids: Vec<Uuid>,
}

impl ValidatedInviteThirdParty {
    /// Parses and validates `proto::CallInviteThirdParty` (`1..=14` unique non-nil UUIDs).
    pub fn parse(raw: &proto::CallInviteThirdParty) -> Result<Self, AppError> {
        let call_id = parse_call_id(&raw.call_id)?;
        if raw.invite_user_ids.is_empty() {
            return Err(AppError::InvalidInput {
                message: "invite_user_ids must not be empty".to_owned(),
            });
        }
        if raw.invite_user_ids.len() > MAX_THIRD_PARTY_INVITES {
            return Err(AppError::RoomCapacityReached);
        }
        let mut seen = HashSet::with_capacity(raw.invite_user_ids.len());
        let mut invite_user_ids = Vec::with_capacity(raw.invite_user_ids.len());
        for raw_uid in &raw.invite_user_ids {
            let uid = Uuid::parse_str(raw_uid.trim()).map_err(|_| AppError::InvalidInput {
                message: "invalid user_id UUID in invite_user_ids".to_owned(),
            })?;
            if uid.is_nil() {
                return Err(AppError::InvalidInput {
                    message: "invite_user_ids must not contain nil UUID".to_owned(),
                });
            }
            if seen.insert(uid) {
                invite_user_ids.push(uid);
            }
        }
        Ok(Self {
            call_id,
            invite_user_ids,
        })
    }
}

/// Validated `SfuControlRequest` boundary wrapper redacting `call_join_token` & `json_params`.
#[derive(Clone)]
pub struct ValidatedSfuControl {
    pub room_id: String,
    pub action: SfuControlAction,
    pub call_join_token: Option<Redacted<String>>,
    pub json_params: Vec<u8>,
}

impl fmt::Debug for ValidatedSfuControl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValidatedSfuControl")
            .field("room_id", &self.room_id)
            .field("action", &self.action)
            .field("has_token", &self.call_join_token.is_some())
            .field("json_params_len", &self.json_params.len())
            .finish()
    }
}

impl ValidatedSfuControl {
    /// Parses and validates `proto::SfuControlRequest`, requiring `call_join_token` on `JOIN`.
    pub fn parse(raw: proto::SfuControlRequest) -> Result<Self, AppError> {
        let room_id = raw.room_id.trim();
        if room_id.is_empty()
            || room_id.len() > MAX_SFU_ROOM_ID_CHARS
            || room_id.chars().any(char::is_control)
        {
            return Err(AppError::InvalidInput {
                message: format!("room_id must be 1..={MAX_SFU_ROOM_ID_CHARS} characters"),
            });
        }
        if raw.action.trim().len() > MAX_CALL_ID_CHARS {
            return Err(AppError::InvalidInput {
                message: "SFU action exceeds max length".to_owned(),
            });
        }
        if raw.json_params.len() > MAX_SFU_JSON_PARAMS_BYTES {
            return Err(AppError::InvalidInput {
                message: format!(
                    "SFU json_params exceeds max size ({MAX_SFU_JSON_PARAMS_BYTES} bytes)"
                ),
            });
        }
        let action: SfuControlAction = raw.action.parse().map_err(AppError::from)?;
        let token_trimmed = raw.call_join_token.trim();
        let (call_join_token, json_params) = if action == SfuControlAction::Join {
            if token_trimmed.is_empty() {
                return Err(AppError::Auth {
                    code: ErrorCode::Unauthenticated,
                });
            }
            let normalized = normalize_join_json_params(raw.json_params, token_trimmed)?;
            (Some(Redacted::new(token_trimmed.to_owned())), normalized)
        } else if token_trimmed.is_empty() {
            (None, raw.json_params)
        } else {
            (
                Some(Redacted::new(token_trimmed.to_owned())),
                raw.json_params,
            )
        };

        Ok(Self {
            room_id: room_id.to_owned(),
            action,
            call_join_token,
            json_params,
        })
    }
}

/// Ensures `JOIN` `json_params` is a JSON object containing `"call_join_token"` (auto-injecting
/// the Protobuf `call_join_token` when missing or empty) while enforcing `<= 16 KiB` (`BLK-G3-P3-01`).
fn normalize_join_json_params(raw: Vec<u8>, token: &str) -> Result<Vec<u8>, AppError> {
    let mut val = if raw.is_empty() || raw.iter().all(u8::is_ascii_whitespace) {
        serde_json::json!({})
    } else {
        serde_json::from_slice::<serde_json::Value>(&raw).map_err(|_| AppError::InvalidInput {
            message: "JOIN json_params must be a valid JSON object".to_owned(),
        })?
    };
    let Some(obj) = val.as_object_mut() else {
        return Err(AppError::InvalidInput {
            message: "JOIN json_params must be a JSON object".to_owned(),
        });
    };
    let has_call_join_token = obj
        .get("call_join_token")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    let has_token_alias = obj
        .get("token")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if has_call_join_token || has_token_alias {
        return Ok(raw);
    }
    obj.remove("token");
    obj.insert(
        "call_join_token".to_owned(),
        serde_json::Value::String(token.to_owned()),
    );
    let encoded = serde_json::to_vec(&val).map_err(|_| AppError::InvalidInput {
        message: "failed to encode normalized JOIN json_params".to_owned(),
    })?;
    if encoded.len() > MAX_SFU_JSON_PARAMS_BYTES {
        return Err(AppError::InvalidInput {
            message: format!(
                "SFU json_params exceeds max size ({MAX_SFU_JSON_PARAMS_BYTES} bytes)"
            ),
        });
    }
    Ok(encoded)
}

/// Snapshot of an in-flight Make-Before-Break P2P -> SFU upgrade invitation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSfuUpgrade {
    pub p2p_call_id: String,
    pub invite_call_id: String,
    pub conversation_id: Uuid,
    pub caller_user_id: Uuid,
    pub caller_device_id: Uuid,
    pub callee_user_id: Uuid,
    pub callee_device_id: Option<Uuid>,
    pub initiator_user_id: Uuid,
    pub initiator_device_id: Uuid,
    pub initiator_display_name: String,
    pub media_kind: CallPushMediaKind,
    pub pending_invitees: Vec<Uuid>,
    pub accepted_invitees: Vec<(Uuid, Uuid)>,
    pub allocated_room_id: Option<String>,
    pub created_at_ms: i64,
}

impl PendingSfuUpgrade {
    /// Returns `P2P caller + P2P callee + accepted invitees` as ordered user IDs.
    #[must_use]
    pub fn participant_user_ids(&self) -> Vec<Uuid> {
        let mut ids = Vec::with_capacity(2 + self.accepted_invitees.len());
        ids.push(self.caller_user_id);
        ids.push(self.callee_user_id);
        for &(uid, _) in &self.accepted_invitees {
            if !ids.contains(&uid) {
                ids.push(uid);
            }
        }
        ids
    }
}

/// Gateway-tracked SFU room participant & eviction state (`US-025`).
#[derive(Debug, Clone)]
pub struct SfuRoomRecord {
    pub room_id: String,
    pub conversation_id: Uuid,
    pub linked_p2p_call_id: Option<String>,
    pub linked_p2p_peers: Option<(Uuid, Uuid)>,
    pub participants: HashMap<Uuid, Uuid>,
    pub kicked_users: HashSet<Uuid>,
    pub created_at_ms: i64,
}
