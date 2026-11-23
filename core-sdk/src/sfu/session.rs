//! Deterministic SFU group session manager, Make-Before-Break P2P->SFU upgrade,
//! `RECONNECT_MEDIA` (`<= 5s`), and `PEER_KICKED` eviction (`US-025`, `US-026`).

use std::fmt;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::secrets::SecretString;
use crate::transport::{CoreErrorCode, TransportError};

use self::session_transitions::{
    dedupe_non_empty, validate_common_join, validate_upgrade_input, wrap_wire,
};
use super::session_types::{
    DirectSfuJoinInput, MIN_SFU_PARTICIPANTS, MakeBeforeBreakUpgradeInput, SfuParticipant,
    SfuRemoteProducer, SfuSessionEffect, SfuSessionPhase,
};
use super::{MAX_SFU_PARTICIPANTS, SfuSessionDescriptor};

#[path = "session_control.rs"]
mod session_control;
#[path = "session_events.rs"]
mod session_events;
#[path = "session_transitions.rs"]
mod session_transitions;

#[derive(Clone)]
pub(super) struct TokenState {
    pub(super) token: SecretString,
    pub(super) expires_at_ms: i64,
}

impl fmt::Debug for TokenState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenState")
            .field("token", &"[REDACTED]")
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub(super) struct ReconnectState {
    pub(super) started_at_ms: i64,
    pub(super) renegotiate_at_ms: i64,
    pub(super) renegotiation_sent: bool,
}

/// Pure clock-injected SFU group session & Make-Before-Break coordinator (`US-025`, `US-026`).
#[derive(Debug, Clone)]
pub struct SfuSessionManager {
    pub(super) local_user_id: String,
    pub(super) local_device_id: String,
    pub(super) phase: SfuSessionPhase,
    pub(super) p2p_call_id: Option<String>,
    pub(super) p2p_connection_active: bool,
    pub(super) descriptor: Option<SfuSessionDescriptor>,
    pub(super) token_state: Option<TokenState>,
    pub(super) participants: Vec<SfuParticipant>,
    pub(super) active_speakers: Vec<String>,
    pub(super) remote_producers: Vec<SfuRemoteProducer>,
    pub(super) invite_started_at_ms: Option<i64>,
    pub(super) handoff_started_at_ms: Option<i64>,
    pub(super) reconnect_state: Option<ReconnectState>,
    pub(super) kicked: bool,
}

impl SfuSessionManager {
    /// Creates a new manager in [`SfuSessionPhase::Idle`].
    #[must_use]
    pub fn new(local_user_id: impl Into<String>, local_device_id: impl Into<String>) -> Self {
        Self {
            local_user_id: local_user_id.into(),
            local_device_id: local_device_id.into(),
            phase: SfuSessionPhase::Idle,
            p2p_call_id: None,
            p2p_connection_active: false,
            descriptor: None,
            token_state: None,
            participants: Vec::new(),
            active_speakers: Vec::new(),
            remote_producers: Vec::new(),
            invite_started_at_ms: None,
            handoff_started_at_ms: None,
            reconnect_state: None,
            kicked: false,
        }
    }

    #[must_use]
    pub const fn phase(&self) -> SfuSessionPhase {
        self.phase
    }

    #[must_use]
    pub const fn is_p2p_connection_active(&self) -> bool {
        self.p2p_connection_active
    }

    #[must_use]
    pub const fn is_room_open(&self) -> bool {
        matches!(
            self.phase,
            SfuSessionPhase::Joining | SfuSessionPhase::Active | SfuSessionPhase::ReconnectingMedia
        )
    }

    #[must_use]
    pub const fn is_kicked(&self) -> bool {
        self.kicked
    }

    #[must_use]
    pub const fn descriptor(&self) -> Option<&SfuSessionDescriptor> {
        self.descriptor.as_ref()
    }

    #[must_use]
    pub fn participants(&self) -> &[SfuParticipant] {
        &self.participants
    }

    #[must_use]
    pub fn active_speakers(&self) -> &[String] {
        &self.active_speakers
    }

    #[must_use]
    pub fn remote_producers(&self) -> &[SfuRemoteProducer] {
        &self.remote_producers
    }

    /// Returns `true` when no unexpired `CallJoinToken` is held at `now_ms`.
    #[must_use]
    pub fn is_token_expired(&self, now_ms: i64) -> bool {
        self.token_state
            .as_ref()
            .is_none_or(|t| now_ms >= t.expires_at_ms)
    }

    /// Remaining lifetime in milliseconds for the held `CallJoinToken` (clamped at `0`).
    #[must_use]
    pub fn token_remaining_ms(&self, now_ms: i64) -> i64 {
        self.token_state
            .as_ref()
            .map_or(0, |t| t.expires_at_ms.saturating_sub(now_ms).max(0))
    }

    /// Attaches an active 1-1 P2P call before initiating Make-Before-Break upgrade (`US-026`).
    pub fn attach_active_p2p_call(
        &mut self,
        call_id: impl Into<String>,
        peer_user_id: impl Into<String>,
    ) -> Result<(), TransportError> {
        let call_id = call_id.into();
        let peer_user_id = peer_user_id.into();
        if call_id.trim().is_empty() || peer_user_id.trim().is_empty() {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "call_id and peer_user_id are required",
            ));
        }
        self.reset_sfu_branch();
        self.kicked = false;
        self.p2p_call_id = Some(call_id);
        self.p2p_connection_active = true;
        self.phase = SfuSessionPhase::Active1to1;
        self.seed_participants(vec![self.local_user_id.clone(), peer_user_id]);
        Ok(())
    }

    /// Invites 3rd+ participants while preserving the 1-1 P2P connection (`US-026`).
    pub fn invite_third_party(
        &mut self,
        call_id: &str,
        invite_user_ids: Vec<String>,
        now_ms: i64,
    ) -> Result<Vec<SfuSessionEffect>, TransportError> {
        self.ensure_p2p_call(call_id, SfuSessionPhase::Active1to1)?;
        let unique = dedupe_non_empty(invite_user_ids);
        if unique.is_empty() {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "at least one invite_user_id is required",
            ));
        }
        let projected = self.participants.len().saturating_add(unique.len());
        if projected < MIN_SFU_PARTICIPANTS {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "group upgrade requires at least 3 participants",
            ));
        }
        if projected > MAX_SFU_PARTICIPANTS {
            return Err(TransportError::new(
                CoreErrorCode::RoomCapacityReached,
                "participant count exceeds max 16 SFU room capacity",
            ));
        }
        let from = self.phase;
        self.phase = SfuSessionPhase::AwaitingThirdPartyAccept;
        self.invite_started_at_ms = Some(now_ms);
        Ok(vec![
            wrap_wire(wire_payload::Body::CallInviteThirdParty(
                proto::CallInviteThirdParty {
                    call_id: call_id.to_owned(),
                    invite_user_ids: unique,
                },
            )),
            SfuSessionEffect::StateChanged {
                from,
                to: SfuSessionPhase::AwaitingThirdPartyAccept,
                room_id: None,
            },
        ])
    }

    /// Cancels a pending third-party invite cleanly while keeping 1-1 P2P active (`US-026`).
    pub fn on_third_party_invite_rejected(
        &mut self,
        call_id: &str,
        reason: &str,
    ) -> Result<Vec<SfuSessionEffect>, TransportError> {
        self.ensure_p2p_call(call_id, SfuSessionPhase::AwaitingThirdPartyAccept)?;
        Ok(self.rollback_upgrade_to_p2p(CoreErrorCode::Conflict, reason))
    }

    /// Opens a parallel SFU transport while keeping the P2P connection active (`<= 1_500 ms`, `US-026`).
    pub fn begin_make_before_break_upgrade(
        &mut self,
        input: MakeBeforeBreakUpgradeInput,
        now_ms: i64,
    ) -> Result<Vec<SfuSessionEffect>, TransportError> {
        if !matches!(
            self.phase,
            SfuSessionPhase::Active1to1 | SfuSessionPhase::AwaitingThirdPartyAccept
        ) || self.p2p_call_id.as_deref() != Some(input.call_id.as_str())
        {
            return Err(TransportError::new(
                CoreErrorCode::Conflict,
                "call must be in Active1to1 or AwaitingThirdPartyAccept for SFU upgrade",
            ));
        }
        if let Err(err) = validate_upgrade_input(&input) {
            if self.phase == SfuSessionPhase::AwaitingThirdPartyAccept {
                let _ = self.rollback_upgrade_to_p2p(err.code(), err.detail());
            }
            return Err(err);
        }
        let from = self.phase;
        self.invite_started_at_ms = None;
        self.handoff_started_at_ms = Some(now_ms);
        self.phase = SfuSessionPhase::UpgradingFromP2p;
        self.p2p_connection_active = true;
        self.store_room_credentials(
            &input.room_id,
            &input.signaling_endpoint,
            input.call_join_token.clone(),
            input.expires_in_secs,
            input.can_publish,
            input.can_screen_share,
            now_ms,
        );
        self.seed_participants(input.participant_user_ids);
        Ok(self.build_join_effects(
            from,
            SfuSessionPhase::UpgradingFromP2p,
            &input.room_id,
            &input.signaling_endpoint,
            &input.call_join_token,
            true,
        ))
    }

    /// Joins an SFU group room (`3..=16` participants, `US-025`) directly.
    pub fn join_group_call(
        &mut self,
        input: DirectSfuJoinInput,
        now_ms: i64,
    ) -> Result<Vec<SfuSessionEffect>, TransportError> {
        if self.kicked {
            return Err(TransportError::new(
                CoreErrorCode::Forbidden,
                "participant was kicked from this SFU room",
            ));
        }
        if !matches!(self.phase, SfuSessionPhase::Idle | SfuSessionPhase::Ended) {
            return Err(TransportError::new(
                CoreErrorCode::Conflict,
                "another SFU or P2P session is already active",
            ));
        }
        validate_common_join(
            &input.room_id,
            &input.signaling_endpoint,
            &input.call_join_token,
            input.expires_in_secs,
            &input.participant_user_ids,
        )?;
        let from = self.phase;
        self.reset_sfu_branch();
        self.p2p_call_id = None;
        self.p2p_connection_active = false;
        self.phase = SfuSessionPhase::Joining;
        self.store_room_credentials(
            &input.room_id,
            &input.signaling_endpoint,
            input.call_join_token.clone(),
            input.expires_in_secs,
            input.can_publish,
            input.can_screen_share,
            now_ms,
        );
        self.seed_participants(input.participant_user_ids);
        Ok(self.build_join_effects(
            from,
            SfuSessionPhase::Joining,
            &input.room_id,
            &input.signaling_endpoint,
            &input.call_join_token,
            false,
        ))
    }
}

#[cfg(test)]
#[path = "session_tests/mod.rs"]
mod tests;
