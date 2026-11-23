//! Control-plane event ingress, `RECONNECT_MEDIA`, token refresh, and timers for [`super::SfuSessionManager`].

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::secrets::SecretString;
use crate::transport::{CoreErrorCode, TransportError};

use super::super::session_types::{
    RECONNECT_MEDIA_MAX_JITTER_MS, SfuControlActionKind, SfuEndReason, SfuSessionEffect,
    SfuSessionPhase,
};
use super::session_transitions::{inject_join_token_param, validate_token, wrap_wire};
use super::{ReconnectState, SfuSessionManager, TokenState};

impl SfuSessionManager {
    /// Rolls back cleanly to `Active1to1` if SFU rejects/errors during upgrade, or ends direct join.
    pub fn on_sfu_control_error(
        &mut self,
        room_id: &str,
        code: CoreErrorCode,
        detail: &str,
    ) -> Result<Vec<SfuSessionEffect>, TransportError> {
        self.ensure_room(room_id)?;
        if matches!(
            self.phase,
            SfuSessionPhase::UpgradingFromP2p | SfuSessionPhase::AwaitingThirdPartyAccept
        ) {
            return Ok(self.rollback_upgrade_to_p2p(code, detail));
        }
        let reason = if code == CoreErrorCode::RoomCapacityReached {
            SfuEndReason::RoomCapacityReached
        } else {
            SfuEndReason::Error
        };
        Ok(self.end_sfu_session(room_id, reason, Some(code)))
    }

    /// Processes an inbound [`proto::SfuEvent`] (`MEDIA_READY`, `PEER_KICKED`, `ACTIVE_SPEAKERS`, etc.).
    pub fn on_sfu_event(
        &mut self,
        event: &proto::SfuEvent,
        now_ms: i64,
    ) -> Result<Vec<SfuSessionEffect>, TransportError> {
        self.ensure_room(&event.room_id)?;
        match event.event_type.trim().to_ascii_uppercase().as_str() {
            "MEDIA_READY" => Ok(self.handle_media_ready(&event.room_id, now_ms)),
            "PEER_JOINED" => self.handle_peer_joined(&event.room_id, &event.peer_user_id),
            "PEER_LEFT" => Ok(self.handle_peer_left(&event.room_id, &event.peer_user_id, false)),
            "NEW_PRODUCER" => Ok(self.handle_producer_event(event, true)),
            "PRODUCER_CLOSED" => Ok(self.handle_producer_event(event, false)),
            "ACTIVE_SPEAKERS" => Ok(self.handle_active_speakers(event)),
            "PEER_KICKED" => Ok(self.handle_peer_kicked(&event.room_id, &event.peer_user_id)),
            _ => Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "unsupported SFU event type",
            )),
        }
    }

    /// Handles server `ReconnectMedia` (`<= 5_000 ms`) without closing the group call room (`US-025`).
    pub fn on_reconnect_media(
        &mut self,
        msg: &proto::ReconnectMedia,
        now_ms: i64,
    ) -> Result<Vec<SfuSessionEffect>, TransportError> {
        if self.kicked {
            return Err(TransportError::new(
                CoreErrorCode::Forbidden,
                "kicked participant cannot reconnect to SFU room",
            ));
        }
        self.ensure_room(&msg.room_id)?;
        if !matches!(
            self.phase,
            SfuSessionPhase::Active | SfuSessionPhase::ReconnectingMedia
        ) {
            return Err(TransportError::new(
                CoreErrorCode::Conflict,
                "RECONNECT_MEDIA requires an Active or ReconnectingMedia room",
            ));
        }
        let jitter = u64::from(msg.jitter_ms).min(RECONNECT_MEDIA_MAX_JITTER_MS);
        let jitter_i64 = i64::try_from(jitter).unwrap_or(2_500);
        let from = self.phase;
        self.phase = SfuSessionPhase::ReconnectingMedia;
        self.reconnect_state = Some(ReconnectState {
            started_at_ms: now_ms,
            renegotiate_at_ms: now_ms.saturating_add(jitter_i64),
            renegotiation_sent: false,
        });
        let mut effects = Vec::new();
        if from != SfuSessionPhase::ReconnectingMedia {
            effects.push(SfuSessionEffect::StateChanged {
                from,
                to: SfuSessionPhase::ReconnectingMedia,
                room_id: Some(msg.room_id.clone()),
            });
        }
        if jitter == 0 {
            self.emit_renegotiation(&msg.room_id, now_ms, &mut effects);
        }
        Ok(effects)
    }

    /// Refreshes the short-lived `CallJoinToken` (`<= 300s`).
    pub fn refresh_join_token(
        &mut self,
        token: SecretString,
        expires_in_secs: u64,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        validate_token(&token, expires_in_secs)?;
        let ttl_ms = i64::try_from(expires_in_secs.saturating_mul(1_000)).unwrap_or(300_000);
        self.token_state = Some(TokenState {
            token,
            expires_at_ms: now_ms.saturating_add(ttl_ms),
        });
        if let Some(desc) = self.descriptor.as_mut() {
            desc.expires_in_secs = expires_in_secs;
        }
        Ok(())
    }

    /// Builds a Protobuf `SfuControlRequest`, attaching `call_join_token` on `JOIN`.
    pub fn build_control_request(
        &self,
        action: SfuControlActionKind,
        json_params: Vec<u8>,
        now_ms: i64,
    ) -> Result<proto::SfuControlRequest, TransportError> {
        let Some(desc) = self.descriptor.as_ref() else {
            return Err(TransportError::new(
                CoreErrorCode::Conflict,
                "no active SFU room descriptor",
            ));
        };
        let (call_join_token, final_params) = if action == SfuControlActionKind::Join {
            let Some(ts) = self.token_state.as_ref() else {
                return Err(TransportError::new(
                    CoreErrorCode::Unauthenticated,
                    "missing CallJoinToken for JOIN",
                ));
            };
            if now_ms >= ts.expires_at_ms {
                return Err(TransportError::new(
                    CoreErrorCode::Unauthenticated,
                    "CallJoinToken expired before JOIN",
                ));
            }
            let tok = ts.token.expose().to_owned();
            let enriched = inject_join_token_param(&json_params, &tok)?;
            (tok, enriched)
        } else {
            (String::new(), json_params)
        };
        Ok(proto::SfuControlRequest {
            room_id: desc.room_id.clone(),
            action: action.as_wire_str().to_owned(),
            call_join_token,
            json_params: final_params,
        })
    }

    /// Advances deterministic handoff (`<= 1.5s`), invite (`45s`), and reconnect (`<= 5s`) timers.
    pub fn tick(&mut self, now_ms: i64) -> Vec<SfuSessionEffect> {
        match self.phase {
            SfuSessionPhase::AwaitingThirdPartyAccept => self.tick_invite_timeout(now_ms),
            SfuSessionPhase::UpgradingFromP2p => self.tick_make_before_break(now_ms),
            SfuSessionPhase::ReconnectingMedia => self.tick_reconnect_media(now_ms),
            _ => Vec::new(),
        }
    }

    /// Cleanly leaves the SFU room and releases the held `CallJoinToken`.
    pub fn leave(&mut self) -> Vec<SfuSessionEffect> {
        let Some(room_id) = self.descriptor.as_ref().map(|d| d.room_id.clone()) else {
            return Vec::new();
        };
        let mut effects = vec![wrap_wire(wire_payload::Body::SfuControlRequest(
            proto::SfuControlRequest {
                room_id: room_id.clone(),
                action: SfuControlActionKind::Leave.as_wire_str().to_owned(),
                call_join_token: String::new(),
                json_params: b"{}".to_vec(),
            },
        ))];
        effects.extend(self.end_sfu_session(&room_id, SfuEndReason::Normal, None));
        effects
    }
}
