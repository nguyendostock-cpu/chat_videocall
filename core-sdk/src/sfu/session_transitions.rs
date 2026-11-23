//! Rollback, teardown, validation, and wire-framing support for [`super::SfuSessionManager`].

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::secrets::SecretString;
use crate::transport::{CoreErrorCode, TransportError};

use super::super::session_types::{
    MAX_CALL_JOIN_TOKEN_TTL_SECS, MIN_SFU_PARTICIPANTS, MakeBeforeBreakUpgradeInput,
    SfuControlActionKind, SfuEndReason, SfuParticipant, SfuSessionEffect, SfuSessionPhase,
};
use super::super::{MAX_SFU_PARTICIPANTS, SfuSessionDescriptor};
use super::{SfuSessionManager, TokenState};

impl SfuSessionManager {
    pub(super) fn rollback_upgrade_to_p2p(
        &mut self,
        code: CoreErrorCode,
        reason: &str,
    ) -> Vec<SfuSessionEffect> {
        let from = self.phase;
        let call_id = self.p2p_call_id.clone().unwrap_or_default();
        let room_id = self.descriptor.as_ref().map(|d| d.room_id.clone());
        let mut effects = Vec::new();
        if let Some(ref rid) = room_id {
            effects.push(SfuSessionEffect::CloseSfuTransport {
                room_id: rid.clone(),
            });
        }
        self.reset_sfu_branch();
        self.phase = SfuSessionPhase::Active1to1;
        self.p2p_connection_active = true;
        effects.push(SfuSessionEffect::UpgradeRolledBackToP2p {
            call_id,
            room_id,
            code,
            reason: reason.to_owned(),
        });
        effects.push(SfuSessionEffect::StateChanged {
            from,
            to: SfuSessionPhase::Active1to1,
            room_id: None,
        });
        effects
    }

    pub(super) fn end_sfu_session(
        &mut self,
        room_id: &str,
        reason: SfuEndReason,
        code: Option<CoreErrorCode>,
    ) -> Vec<SfuSessionEffect> {
        let from = self.phase;
        self.reset_sfu_branch();
        self.p2p_connection_active = false;
        self.phase = SfuSessionPhase::Ended;
        vec![
            SfuSessionEffect::CloseSfuTransport {
                room_id: room_id.to_owned(),
            },
            SfuSessionEffect::StateChanged {
                from,
                to: SfuSessionPhase::Ended,
                room_id: Some(room_id.to_owned()),
            },
            SfuSessionEffect::SessionEnded {
                room_id: room_id.to_owned(),
                reason,
                code,
            },
        ]
    }

    pub(super) fn build_join_effects(
        &self,
        from: SfuSessionPhase,
        to: SfuSessionPhase,
        room_id: &str,
        signaling_endpoint: &str,
        call_join_token: &SecretString,
        for_make_before_break: bool,
    ) -> Vec<SfuSessionEffect> {
        vec![
            SfuSessionEffect::OpenSfuTransport {
                room_id: room_id.to_owned(),
                signaling_endpoint: signaling_endpoint.to_owned(),
                for_make_before_break,
            },
            wrap_wire(wire_payload::Body::SfuControlRequest(
                proto::SfuControlRequest {
                    room_id: room_id.to_owned(),
                    action: SfuControlActionKind::Join.as_wire_str().to_owned(),
                    call_join_token: call_join_token.expose().to_owned(),
                    json_params: serde_json::json!({
                        "device_id": self.local_device_id,
                        "call_join_token": call_join_token.expose(),
                    })
                    .to_string()
                    .into_bytes(),
                },
            )),
            SfuSessionEffect::StateChanged {
                from,
                to,
                room_id: Some(room_id.to_owned()),
            },
        ]
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn store_room_credentials(
        &mut self,
        room_id: &str,
        signaling_endpoint: &str,
        token: SecretString,
        expires_in_secs: u64,
        can_publish: bool,
        can_screen_share: bool,
        now_ms: i64,
    ) {
        self.descriptor = Some(SfuSessionDescriptor {
            room_id: room_id.to_owned(),
            signaling_endpoint: signaling_endpoint.to_owned(),
            can_publish,
            can_screen_share,
            expires_in_secs,
        });
        let ttl_ms = i64::try_from(expires_in_secs.saturating_mul(1_000)).unwrap_or(300_000);
        self.token_state = Some(TokenState {
            token,
            expires_at_ms: now_ms.saturating_add(ttl_ms),
        });
    }

    pub(super) fn seed_participants(&mut self, ids: Vec<String>) {
        self.participants = dedupe_non_empty(ids)
            .into_iter()
            .map(|user_id| SfuParticipant {
                user_id,
                can_publish: true,
                can_screen_share: true,
            })
            .collect();
    }

    pub(super) fn reset_sfu_branch(&mut self) {
        self.descriptor = None;
        self.token_state = None;
        self.remote_producers.clear();
        self.active_speakers.clear();
        self.invite_started_at_ms = None;
        self.handoff_started_at_ms = None;
        self.reconnect_state = None;
    }

    pub(super) fn ensure_p2p_call(
        &self,
        call_id: &str,
        expected: SfuSessionPhase,
    ) -> Result<(), TransportError> {
        if self.phase != expected || self.p2p_call_id.as_deref() != Some(call_id) {
            return Err(TransportError::new(
                CoreErrorCode::Conflict,
                "invalid P2P call state for SFU upgrade operation",
            ));
        }
        Ok(())
    }

    pub(super) fn ensure_room(&self, room_id: &str) -> Result<(), TransportError> {
        if self.descriptor.as_ref().map(|d| d.room_id.as_str()) != Some(room_id) {
            return Err(TransportError::new(
                CoreErrorCode::Conflict,
                "SFU event room_id does not match active room",
            ));
        }
        Ok(())
    }
}

pub(super) fn validate_upgrade_input(
    input: &MakeBeforeBreakUpgradeInput,
) -> Result<(), TransportError> {
    validate_common_join(
        &input.room_id,
        &input.signaling_endpoint,
        &input.call_join_token,
        input.expires_in_secs,
        &input.participant_user_ids,
    )?;
    if dedupe_non_empty(input.participant_user_ids.clone()).len() < MIN_SFU_PARTICIPANTS {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "Make-Before-Break upgrade requires at least 3 participants",
        ));
    }
    Ok(())
}

pub(super) fn validate_common_join(
    room_id: &str,
    signaling_endpoint: &str,
    token: &SecretString,
    expires_in_secs: u64,
    participants: &[String],
) -> Result<(), TransportError> {
    if room_id.trim().is_empty() || signaling_endpoint.trim().is_empty() {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "room_id and signaling_endpoint are required",
        ));
    }
    validate_token(token, expires_in_secs)?;
    if participants.len() > MAX_SFU_PARTICIPANTS {
        return Err(TransportError::new(
            CoreErrorCode::RoomCapacityReached,
            "SFU room participant count exceeds 16",
        ));
    }
    Ok(())
}

pub(super) fn validate_token(
    token: &SecretString,
    expires_in_secs: u64,
) -> Result<(), TransportError> {
    if token.expose().trim().is_empty() {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "call_join_token must not be empty",
        ));
    }
    if expires_in_secs == 0 || expires_in_secs > MAX_CALL_JOIN_TOKEN_TTL_SECS {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "call_join_token TTL must be within 1..=300 seconds",
        ));
    }
    Ok(())
}

pub(super) fn dedupe_non_empty(items: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(items.len());
    for raw in items {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing: &String| existing == trimmed) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

pub(super) fn wrap_wire(body: wire_payload::Body) -> SfuSessionEffect {
    SfuSessionEffect::SendWireSignal(Box::new(proto::WirePayload { body: Some(body) }))
}

pub(super) fn inject_join_token_param(
    json_params: &[u8],
    token: &str,
) -> Result<Vec<u8>, TransportError> {
    let mut map = if json_params.iter().all(u8::is_ascii_whitespace) {
        serde_json::Map::new()
    } else {
        match serde_json::from_slice::<serde_json::Value>(json_params) {
            Ok(serde_json::Value::Object(obj)) => obj,
            _ => {
                return Err(TransportError::new(
                    CoreErrorCode::InvalidInput,
                    "JOIN json_params must be a valid JSON object",
                ));
            }
        }
    };
    map.insert(
        "call_join_token".to_owned(),
        serde_json::Value::String(token.to_owned()),
    );
    serde_json::to_vec(&serde_json::Value::Object(map)).map_err(|_| {
        TransportError::new(
            CoreErrorCode::Internal,
            "failed to serialize JOIN json_params",
        )
    })
}
