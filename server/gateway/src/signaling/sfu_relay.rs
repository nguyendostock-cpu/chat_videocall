//! Imperative shell for SFU control forwarding (`SfuControlRequest` -> `SfuControlResponse`),
//! `SfuEvent` broadcasting, `< 3s` mid-call `kick_participant`, and `ReconnectMedia` (`US-025`, `WP-24`).

use std::sync::{Arc, Mutex, MutexGuard};

use tracing::warn;
use uuid::Uuid;

use chat_common::config::SfuConfig;
use chat_common::error::{AppError, ErrorCode};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sfu_node::{
    SfuControlAction, SfuControlEnvelope, SfuEmittedEvent, SfuEventKind, SfuMediaBackend,
    SfuTokenVerifier,
};

use crate::modules::calls::CallJoinTokenSigner;
use crate::ws::{AuthenticatedSession, FramePriority};

use super::CallSignalingManager;
use super::sfu_repo::SfuInviteChecker;
use super::sfu_types::{SfuUpgradeDeps, ValidatedSfuControl};
use super::sfu_upgrade::SfuUpgradeRegistry;

/// Thread-safe SFU runtime state owned by [`CallSignalingManager`].
#[derive(Debug, Default)]
pub(super) struct SfuSignalingContext {
    pub(super) deps: SfuUpgradeDeps,
    pub(super) registry: Mutex<SfuUpgradeRegistry>,
}

pub(super) struct ResolvedSfuUpgradeParts<'a> {
    pub(super) config: &'a Arc<SfuConfig>,
    pub(super) backend: &'a Arc<dyn SfuMediaBackend>,
    pub(super) signer: &'a Arc<CallJoinTokenSigner>,
    pub(super) invite_checker: &'a Option<Arc<dyn SfuInviteChecker>>,
}

impl CallSignalingManager {
    /// Attaches Phase 3 SFU dependencies for Make-Before-Break upgrades and group call control.
    #[must_use]
    pub fn with_sfu(mut self, sfu: SfuUpgradeDeps) -> Self {
        self.sfu.deps = sfu;
        self
    }

    /// Returns `true` if `call_id` currently has an active pending Make-Before-Break upgrade.
    #[must_use]
    pub fn has_pending_upgrade(&self, call_id: &str) -> bool {
        self.lock_sfu_registry().has_pending_upgrade(call_id)
    }

    /// Number of currently tracked active SFU rooms on the gateway.
    #[must_use]
    pub fn active_sfu_room_count(&self) -> usize {
        self.lock_sfu_registry().active_room_count()
    }

    /// Evicts `user_id` from SFU `room_id` (`< 3s` SLA), blocks reconnect, and broadcasts `PEER_KICKED`.
    pub async fn kick_participant(&self, room_id: &str, user_id: Uuid) -> Result<usize, AppError> {
        let backend = self.require_sfu_backend()?;
        let remaining_peers = {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.mark_kicked(room_id, user_id)
        };
        let events = backend
            .kick_participant(room_id, user_id)
            .await
            .map_err(AppError::from)?;

        let mut delivered = self.emit_sfu_events(&events);
        if events.is_empty() {
            let wire = peer_kicked_wire(room_id, user_id);
            delivered = delivered.saturating_add(self.deps.ws.send_to_user(
                user_id,
                &wire,
                FramePriority::Control,
            ));
            for &(peer_uid, peer_did) in &remaining_peers {
                delivered = delivered.saturating_add(self.deps.ws.send_to_device(
                    peer_uid,
                    peer_did,
                    &wire,
                    FramePriority::Control,
                ));
            }
        }
        Ok(delivered)
    }

    /// Evicts `user_id` from every SFU room & pending upgrade tied to `conversation_id` (`< 3s`).
    pub async fn kick_participant_from_conversation(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<usize, AppError> {
        let room_ids = {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.remove_user_from_conv_upgrades(conversation_id, user_id);
            sfu_reg.rooms_for_conversation(conversation_id)
        };
        let mut total = 0_usize;
        for room_id in room_ids {
            total = total.saturating_add(self.kick_participant(&room_id, user_id).await?);
        }
        Ok(total)
    }

    /// Broadcasts `ReconnectMedia` (67) with staggered bounded jitter (`<= max_jitter_ms`)
    /// to every active participant in `room_id` without closing their call window (`<= 5s`).
    #[must_use]
    pub fn broadcast_reconnect_media(
        &self,
        room_id: &str,
        reason: &str,
        max_jitter_ms: u32,
    ) -> usize {
        let participants = self.lock_sfu_registry().room_participants(room_id);
        let cap = max_jitter_ms.max(1);
        let mut delivered = 0_usize;
        for (idx, (uid, did)) in participants.into_iter().enumerate() {
            let idx_u32 = u32::try_from(idx).unwrap_or(0);
            let jitter_ms = idx_u32.saturating_mul(150) % (cap.saturating_add(1));
            let wire = proto::WirePayload {
                body: Some(wire_payload::Body::ReconnectMedia(proto::ReconnectMedia {
                    room_id: room_id.to_owned(),
                    jitter_ms,
                    reason: reason.to_owned(),
                })),
            };
            delivered = delivered.saturating_add(self.deps.ws.send_to_device(
                uid,
                did,
                &wire,
                FramePriority::Control,
            ));
        }
        delivered
    }

    /// Broadcasts `ReconnectMedia` across all active SFU rooms (e.g. worker restart / drain).
    #[must_use]
    pub fn broadcast_reconnect_media_all(&self, reason: &str, max_jitter_ms: u32) -> usize {
        let room_ids = self.lock_sfu_registry().all_room_ids();
        room_ids
            .into_iter()
            .map(|rid| self.broadcast_reconnect_media(&rid, reason, max_jitter_ms))
            .sum()
    }

    /// Translates SFU backend [`SfuEmittedEvent`]s into `SfuEvent` (66) frames (`FramePriority::Control`).
    #[must_use]
    pub fn emit_sfu_events(&self, events: &[SfuEmittedEvent]) -> usize {
        let mut delivered = 0_usize;
        for ev in events {
            let wire = proto::WirePayload {
                body: Some(wire_payload::Body::SfuEvent(proto::SfuEvent {
                    room_id: ev.room_id.clone(),
                    event_type: ev.kind.as_str().to_owned(),
                    peer_user_id: ev.peer_user_id.to_string(),
                    json_payload: ev.json_payload.clone(),
                })),
            };
            let participants = self.lock_sfu_registry().room_participants(&ev.room_id);
            let mut target_saw_peer = false;
            for &(uid, did) in &participants {
                if uid == ev.peer_user_id {
                    target_saw_peer = true;
                }
                delivered = delivered.saturating_add(self.deps.ws.send_to_device(
                    uid,
                    did,
                    &wire,
                    FramePriority::Control,
                ));
            }
            if !target_saw_peer
                && matches!(ev.kind, SfuEventKind::PeerKicked | SfuEventKind::MediaReady)
            {
                delivered = delivered.saturating_add(self.deps.ws.send_to_user(
                    ev.peer_user_id,
                    &wire,
                    FramePriority::Control,
                ));
            }
        }
        delivered
    }

    /// Reaps SFU rooms that stayed `<= 1` participant past `empty_room_timeout_secs` (`60s`).
    pub async fn reap_empty_sfu_rooms(&self) -> Result<Vec<String>, AppError> {
        let backend = self.require_sfu_backend()?;
        let now_unix_secs = self.deps.clock.now_unix_secs();
        let timeout_secs = self.sfu.deps.config.empty_room_timeout_secs.max(1);
        let reaped = backend
            .reap_empty_rooms(now_unix_secs, timeout_secs)
            .await
            .map_err(AppError::from)?;
        if !reaped.is_empty() {
            let mut sfu_reg = self.lock_sfu_registry();
            for room_id in &reaped {
                sfu_reg.remove_room(room_id);
            }
        }
        Ok(reaped)
    }

    pub(super) async fn handle_sfu_control(
        &self,
        session: &AuthenticatedSession,
        raw: proto::SfuControlRequest,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        let parsed = ValidatedSfuControl::parse(raw)?;
        let (backend, verifier) = self.require_sfu_control_parts()?;

        self.authorize_sfu_control(session, &parsed, verifier)?;

        let room_id = parsed.room_id.clone();
        let action = parsed.action;
        let outcome = backend
            .handle_control(SfuControlEnvelope {
                room_id: parsed.room_id,
                user_id: session.user_id,
                device_id: session.device_id,
                action,
                json_params: parsed.json_params,
            })
            .await
            .map_err(AppError::from)?;

        self.sync_room_membership_on_control(session, &room_id, action);
        let _ = self.emit_sfu_events(&outcome.events);

        Ok(Some(proto::WirePayload {
            body: Some(wire_payload::Body::SfuControlResponse(
                proto::SfuControlResponse {
                    room_id: outcome.room_id,
                    action: outcome.action.as_str().to_owned(),
                    json_result: outcome.json_result,
                },
            )),
        }))
    }

    fn authorize_sfu_control(
        &self,
        session: &AuthenticatedSession,
        parsed: &ValidatedSfuControl,
        verifier: &SfuTokenVerifier,
    ) -> Result<(), AppError> {
        let sfu_reg = self.lock_sfu_registry();
        if sfu_reg.is_kicked(&parsed.room_id, session.user_id) {
            return Err(AppError::Forbidden);
        }
        if parsed.action == SfuControlAction::Join {
            drop(sfu_reg);
            let token = parsed.call_join_token.as_ref().ok_or(AppError::Auth {
                code: ErrorCode::Unauthenticated,
            })?;
            let now_unix_secs = self.deps.clock.now_unix_secs();
            let claims = verifier
                .verify_join_token(token.expose(), &parsed.room_id, now_unix_secs)
                .map_err(AppError::from)?;
            if claims.sub != session.user_id
                || (!claims.did.is_nil() && claims.did != session.device_id)
            {
                return Err(AppError::Forbidden);
            }
            return Ok(());
        }
        if !sfu_reg.is_joined(&parsed.room_id, session.user_id) {
            return Err(AppError::Forbidden);
        }
        Ok(())
    }

    fn sync_room_membership_on_control(
        &self,
        session: &AuthenticatedSession,
        room_id: &str,
        action: SfuControlAction,
    ) {
        let now_ms = self.deps.clock.now_unix_millis();
        let mut sfu_reg = self.lock_sfu_registry();
        match action {
            SfuControlAction::Join => {
                sfu_reg.record_join(
                    room_id,
                    Uuid::nil(),
                    session.user_id,
                    session.device_id,
                    now_ms,
                );
            }
            SfuControlAction::Leave => {
                sfu_reg.record_leave(room_id, session.user_id);
            }
            _ => {}
        }
    }

    pub(super) fn require_sfu_upgrade_parts(
        &self,
    ) -> Result<ResolvedSfuUpgradeParts<'_>, AppError> {
        if !self.sfu.deps.config.enabled {
            return Err(AppError::ExternalUnavailable {
                service: "sfu_node",
            });
        }
        let backend = self
            .sfu
            .deps
            .backend
            .as_ref()
            .ok_or(AppError::ExternalUnavailable {
                service: "sfu_node",
            })?;
        let signer = self
            .sfu
            .deps
            .token_signer
            .as_ref()
            .ok_or(AppError::ExternalUnavailable {
                service: "sfu_token_signer",
            })?;
        Ok(ResolvedSfuUpgradeParts {
            config: &self.sfu.deps.config,
            backend,
            signer,
            invite_checker: &self.sfu.deps.invite_checker,
        })
    }

    fn require_sfu_backend(&self) -> Result<&Arc<dyn SfuMediaBackend>, AppError> {
        if !self.sfu.deps.config.enabled {
            return Err(AppError::ExternalUnavailable {
                service: "sfu_node",
            });
        }
        self.sfu
            .deps
            .backend
            .as_ref()
            .ok_or(AppError::ExternalUnavailable {
                service: "sfu_node",
            })
    }

    fn require_sfu_control_parts(
        &self,
    ) -> Result<(&Arc<dyn SfuMediaBackend>, &Arc<SfuTokenVerifier>), AppError> {
        let backend = self.require_sfu_backend()?;
        let verifier =
            self.sfu
                .deps
                .token_verifier
                .as_ref()
                .ok_or(AppError::ExternalUnavailable {
                    service: "sfu_token_verifier",
                })?;
        Ok((backend, verifier))
    }

    pub(super) fn lock_sfu_registry(&self) -> MutexGuard<'_, SfuUpgradeRegistry> {
        match self.sfu.registry.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                warn!(
                    service = "gateway",
                    "SFU upgrade registry mutex poisoned; recovering"
                );
                poisoned.into_inner()
            }
        }
    }
}

fn peer_kicked_wire(room_id: &str, user_id: Uuid) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::SfuEvent(proto::SfuEvent {
            room_id: room_id.to_owned(),
            event_type: SfuEventKind::PeerKicked.as_str().to_owned(),
            peer_user_id: user_id.to_string(),
            json_payload: Vec::new(),
        })),
    }
}
