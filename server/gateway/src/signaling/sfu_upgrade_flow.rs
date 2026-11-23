//! Imperative shell for Make-Before-Break P2P-to-SFU upgrade (`CallInviteThirdParty`,
//! `CallAnswer`, `CallReject`, `45s` timeout, and clean SFU allocation rollback; `US-026`, `WP-24`).

use uuid::Uuid;

use chat_common::config::MAX_SFU_PARTICIPANTS_PER_ROOM;
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sfu_node::SfuRoomSpec;

use crate::push::{CallCancelPushReason, CallCancelPushRequest};
use crate::ws::{AuthenticatedSession, FramePriority};

use super::CallSignalingManager;
use super::relay::call_cancel_payload;
use super::sfu_types::{PendingSfuUpgrade, ValidatedInviteThirdParty};
use super::sfu_upgrade::{StartPendingUpgradeParams, UpgradeAnswerOutcome, UpgradeRejectOutcome};
use super::types::CallPhase;

impl CallSignalingManager {
    /// Handles `CallInviteThirdParty` (62) while preserving the active 1-1 P2P call.
    pub(super) async fn handle_invite_third_party(
        &self,
        session: &AuthenticatedSession,
        raw: &proto::CallInviteThirdParty,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        let parsed = ValidatedInviteThirdParty::parse(raw)?;
        let sfu = self.require_sfu_upgrade_parts()?;
        let now_ms = self.deps.clock.now_unix_millis();

        let p2p = self.snapshot_active_p2p_for_upgrade(
            &parsed.call_id,
            session.user_id,
            &parsed.invite_user_ids,
        )?;
        let existing = [p2p.caller_user_id, p2p.callee_user_id];
        let display_name = match &sfu.invite_checker {
            Some(checker) => {
                checker
                    .verify_third_party_invites(session.user_id, &existing, &parsed.invite_user_ids)
                    .await?
            }
            None => "Caller".to_owned(),
        };

        let rooms = sfu.backend.list_rooms().await.map_err(AppError::from)?;
        if rooms.len() >= sfu.config.max_rooms {
            return Err(AppError::RoomCapacityReached);
        }

        let upgrade = {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.start_pending_upgrade(
                &p2p,
                StartPendingUpgradeParams {
                    initiator_user_id: session.user_id,
                    initiator_device_id: session.device_id,
                    initiator_display_name: display_name,
                    invite_user_ids: parsed.invite_user_ids,
                    max_participants_per_room: sfu.config.max_participants_per_room,
                    now_ms,
                },
            )?
        };

        self.dispatch_third_party_invites(&upgrade).await;
        Ok(None)
    }

    /// Resolves `CallAnswer` if it targets a pending Make-Before-Break upgrade invite.
    /// Returns `Ok(true)` if handled as an upgrade, `Ok(false)` to proceed with normal 1-1 P2P.
    pub(super) async fn try_handle_upgrade_answer(
        &self,
        session: &AuthenticatedSession,
        raw: &proto::CallAnswer,
    ) -> Result<bool, AppError> {
        let answer_outcome = {
            let mut sfu_reg = self.lock_sfu_registry();
            let Some(p2p_id) = sfu_reg.resolve_upgrade_p2p_id(&raw.call_id, session.user_id) else {
                return Ok(false);
            };
            sfu_reg.apply_invitee_answer(&p2p_id, session.user_id, session.device_id)?
        };

        match answer_outcome {
            UpgradeAnswerOutcome::AllocateAndUpgrade {
                candidate_room_id,
                upgrade,
                accepting_user_id,
                accepting_device_id,
            } => {
                self.allocate_and_broadcast_sfu_upgrade(
                    &candidate_room_id,
                    &upgrade,
                    accepting_user_id,
                    accepting_device_id,
                )
                .await?;
            }
            UpgradeAnswerOutcome::JoinAllocatedRoom {
                room_id,
                upgrade,
                accepting_user_id,
                accepting_device_id,
            } => {
                self.send_upgrade_to_late_joiner(
                    &room_id,
                    &upgrade,
                    accepting_user_id,
                    accepting_device_id,
                )?;
            }
        }
        Ok(true)
    }

    /// Resolves `CallReject` if it targets a pending Make-Before-Break upgrade invite.
    pub(super) async fn try_handle_upgrade_reject(
        &self,
        session: &AuthenticatedSession,
        raw: &proto::CallReject,
        reason: &str,
    ) -> Result<bool, AppError> {
        let outcome = {
            let mut sfu_reg = self.lock_sfu_registry();
            let Some(p2p_id) = sfu_reg.resolve_upgrade_p2p_id(&raw.call_id, session.user_id) else {
                return Ok(false);
            };
            sfu_reg.apply_invitee_reject(&p2p_id, session.user_id)?
        };
        let now_ms = self.deps.clock.now_unix_millis();
        match outcome {
            UpgradeRejectOutcome::SingleInviteeDeclined {
                invite_call_id,
                initiator_user_id,
                initiator_device_id,
                declined_user_id,
            } => {
                self.notify_upgrade_reject(
                    &invite_call_id,
                    initiator_user_id,
                    initiator_device_id,
                    declined_user_id,
                    session.device_id,
                    reason,
                    now_ms,
                )
                .await;
            }
            UpgradeRejectOutcome::RolledBackAllDeclined {
                upgrade,
                declined_user_id,
            } => {
                self.notify_upgrade_reject(
                    &upgrade.invite_call_id,
                    upgrade.initiator_user_id,
                    upgrade.initiator_device_id,
                    declined_user_id,
                    session.device_id,
                    reason,
                    now_ms,
                )
                .await;
            }
        }
        Ok(true)
    }

    /// Sweeps pending P2P->SFU upgrades older than `ring_timeout_ms` (`45s`) without touching P2P.
    pub(super) async fn sweep_expired_upgrades(&self, now_ms: i64) -> usize {
        let expired = {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.collect_expired_upgrades(now_ms, self.deps.ring_timeout_ms)
        };
        let count = expired.len();
        for upgrade in expired {
            let timeout_wire = proto::WirePayload {
                body: Some(wire_payload::Body::CallTimeout(proto::CallTimeout {
                    call_id: upgrade.invite_call_id.clone(),
                })),
            };
            let _ = self.deps.ws.send_to_device(
                upgrade.initiator_user_id,
                upgrade.initiator_device_id,
                &timeout_wire,
                FramePriority::Control,
            );
            for &invitee in &upgrade.pending_invitees {
                let _ = self
                    .deps
                    .ws
                    .send_to_user(invitee, &timeout_wire, FramePriority::Control);
                let _ = self
                    .deps
                    .push
                    .send_call_cancel(CallCancelPushRequest {
                        call_id: upgrade.invite_call_id.clone(),
                        conversation_id: upgrade.conversation_id,
                        caller_user_id: upgrade.initiator_user_id,
                        recipient_user_id: invitee,
                        reason: CallCancelPushReason::Timeout,
                        exclude_device_id: None,
                        created_at_ms: now_ms,
                    })
                    .await;
            }
        }
        count
    }

    /// Cancels any pending third-party upgrade when the parent 1-1 P2P call hangs up.
    pub(super) async fn cancel_upgrade_on_p2p_hangup(&self, p2p_call_id: &str, now_ms: i64) {
        let maybe_upgrade = {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.cancel_for_p2p_hangup(p2p_call_id)
        };
        let Some(upgrade) = maybe_upgrade else {
            return;
        };
        let cancel_wire = call_cancel_payload(upgrade.invite_call_id.clone(), "PARENT_CALL_ENDED");
        for &invitee in &upgrade.pending_invitees {
            let _ = self
                .deps
                .ws
                .send_to_user(invitee, &cancel_wire, FramePriority::Control);
            let _ = self
                .deps
                .push
                .send_call_cancel(CallCancelPushRequest {
                    call_id: upgrade.invite_call_id.clone(),
                    conversation_id: upgrade.conversation_id,
                    caller_user_id: upgrade.initiator_user_id,
                    recipient_user_id: invitee,
                    reason: CallCancelPushReason::Hangup,
                    exclude_device_id: None,
                    created_at_ms: now_ms,
                })
                .await;
        }
    }

    fn snapshot_active_p2p_for_upgrade(
        &self,
        call_id: &str,
        actor_user_id: Uuid,
        invite_user_ids: &[Uuid],
    ) -> Result<super::types::CallSession, AppError> {
        let reg = self.lock_registry();
        let p2p = reg.get_call(call_id).ok_or(AppError::NotFound)?.clone();
        if p2p.caller_user_id != actor_user_id && p2p.callee_user_id != actor_user_id {
            return Err(AppError::Forbidden);
        }
        if p2p.phase != CallPhase::Active {
            return Err(AppError::Conflict {
                message: "1-1 call must be active before upgrading to SFU".to_owned(),
            });
        }
        for &uid in invite_user_ids {
            if reg.is_user_in_call(uid) {
                return Err(AppError::Conflict {
                    message: "invited user is already in another call".to_owned(),
                });
            }
        }
        Ok(p2p)
    }

    async fn allocate_and_broadcast_sfu_upgrade(
        &self,
        candidate_room_id: &str,
        upgrade: &PendingSfuUpgrade,
        accepting_user_id: Uuid,
        accepting_device_id: Uuid,
    ) -> Result<(), AppError> {
        let sfu = self.require_sfu_upgrade_parts()?;
        let now_unix_secs = self.deps.clock.now_unix_secs();
        let now_ms = self.deps.clock.now_unix_millis();
        let max_participants = sfu
            .config
            .max_participants_per_room
            .min(MAX_SFU_PARTICIPANTS_PER_ROOM);

        let alloc_res = sfu
            .backend
            .allocate_room(SfuRoomSpec {
                room_id: candidate_room_id.to_owned(),
                conversation_id: upgrade.conversation_id,
                max_participants,
                created_at_unix_secs: now_unix_secs,
            })
            .await;

        let summary = match alloc_res {
            Ok(summary) => summary,
            Err(sfu_err) => {
                self.rollback_upgrade_after_sfu_error(
                    sfu.backend.as_ref(),
                    candidate_room_id,
                    upgrade,
                    accepting_user_id,
                    sfu_err.error_code().as_str(),
                    now_ms,
                )
                .await;
                return Err(AppError::from(sfu_err));
            }
        };

        self.commit_and_broadcast_upgrade(
            &summary.room_id,
            upgrade,
            accepting_user_id,
            accepting_device_id,
            now_unix_secs,
            now_ms,
        )
        .await
    }

    async fn commit_and_broadcast_upgrade(
        &self,
        room_id: &str,
        upgrade: &PendingSfuUpgrade,
        accepting_user_id: Uuid,
        accepting_device_id: Uuid,
        now_unix_secs: i64,
        now_ms: i64,
    ) -> Result<(), AppError> {
        let sfu = self.require_sfu_upgrade_parts()?;
        {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.commit_room_allocation(
                &upgrade.p2p_call_id,
                room_id.to_owned(),
                upgrade.conversation_id,
                now_ms,
            );
        }
        let participant_strings: Vec<String> = upgrade
            .participant_user_ids()
            .into_iter()
            .map(|id| id.to_string())
            .collect();
        self.deliver_upgrade_to_all_peers(
            room_id,
            upgrade,
            accepting_user_id,
            accepting_device_id,
            &participant_strings,
            sfu.signer.as_ref(),
            &sfu.config.signaling_endpoint,
            sfu.config.join_token_ttl_secs,
            now_unix_secs,
        )?;
        self.suppress_invitee_sibling_devices(
            upgrade,
            accepting_user_id,
            accepting_device_id,
            now_ms,
        )
        .await;
        Ok(())
    }
}
