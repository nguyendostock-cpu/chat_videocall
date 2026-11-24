//! Make-Before-Break P2P-to-SFU upgrade state transitions for [`super::sfu_state::SfuRuntimeState`].

use tokio::sync::oneshot;
use tracing::debug;

use chat_proto::v1 as proto;

use crate::secrets::SecretString;
use crate::sfu::{
    MakeBeforeBreakUpgradeInput, SfuSessionManager, SfuSessionPhase, SfuViewportProfile,
};

use super::dto_calls::SfuJoinInfoDto;
use super::error::{CoreError, CoreErrorCode};
use super::sfu_state::{SfuRuntimeState, extract_first_wire};

pub(super) struct PendingUpgradeWaiter {
    pub(super) p2p_call_id: String,
    pub(super) tx: oneshot::Sender<Result<SfuJoinInfoDto, CoreError>>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct UpgradeToSfuCtx<'a> {
    pub(super) local_user_id: &'a str,
    pub(super) local_device_id: &'a str,
    pub(super) peer_hint: &'a str,
    pub(super) profile: SfuViewportProfile,
    pub(super) expires_in_secs: u64,
    pub(super) sframe_required: bool,
    pub(super) now_ms: i64,
}

impl SfuRuntimeState {
    pub(super) fn prepare_p2p_upgrade_invite(
        &self,
        call_id: &str,
        local_user_id: &str,
        local_device_id: &str,
        peer_user_id: &str,
        invite_user_ids: Vec<String>,
        now_ms: i64,
    ) -> Result<
        (
            proto::WirePayload,
            oneshot::Receiver<Result<SfuJoinInfoDto, CoreError>>,
        ),
        CoreError,
    > {
        if self.has_open_room() {
            return Err(CoreError::from_code(CoreErrorCode::Conflict));
        }
        let payload = {
            let mut mgr = self
                .manager
                .lock()
                .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
            if matches!(mgr.phase(), SfuSessionPhase::Idle | SfuSessionPhase::Ended) {
                *mgr = SfuSessionManager::new(local_user_id, local_device_id);
                let peer = if peer_user_id.trim().is_empty() {
                    "peer"
                } else {
                    peer_user_id.trim()
                };
                mgr.attach_active_p2p_call(call_id, peer)?;
            }
            let effects = mgr.invite_third_party(call_id, invite_user_ids, now_ms)?;
            extract_first_wire(effects)
                .ok_or_else(|| CoreError::from_code(CoreErrorCode::Internal))?
        };
        let (tx, rx) = oneshot::channel();
        if let Ok(mut g) = self.pending_upgrade.lock() {
            *g = Some(PendingUpgradeWaiter {
                p2p_call_id: call_id.to_owned(),
                tx,
            });
        }
        if let Ok(mut g) = self.active_p2p_call_id.lock() {
            *g = Some(call_id.to_owned());
        }
        Ok((payload, rx))
    }

    pub(super) fn fail_pending_upgrade(&self, call_id: &str, reason: &str, err: CoreError) {
        self.rollback_fsm_on_upgrade_failure(call_id, reason, &err);
        if let Ok(mut g) = self.pending_upgrade.lock()
            && g.as_ref().is_some_and(|w| w.p2p_call_id == call_id)
            && let Some(waiter) = g.take()
        {
            // Caller may already have timed out waiting for the upgrade response.
            let _ = waiter.tx.send(Err(err));
        }
    }

    fn rollback_fsm_on_upgrade_failure(&self, call_id: &str, reason: &str, err: &CoreError) {
        let Ok(mut mgr) = self.manager.lock() else {
            return;
        };
        let rollback_outcome = match mgr.phase() {
            SfuSessionPhase::AwaitingThirdPartyAccept => Some((
                "third-party reject",
                mgr.on_third_party_invite_rejected(call_id, reason),
            )),
            SfuSessionPhase::UpgradingFromP2p => {
                mgr.descriptor().map(|d| d.room_id.clone()).map(|room_id| {
                    (
                        "SFU control error",
                        mgr.on_sfu_control_error(&room_id, err.code.to_transport(), reason),
                    )
                })
            }
            _ => None,
        };
        if let Some((stage, Err(fsm_err))) = rollback_outcome {
            debug!(
                target: "core_sdk::api::sfu_state",
                stage,
                error = %fsm_err,
                "ignored upgrade rollback mismatch"
            );
        }
    }

    pub(super) fn apply_upgrade_to_sfu(
        &self,
        ctx: UpgradeToSfuCtx<'_>,
        msg: &proto::CallUpgradeToSfu,
    ) -> Result<SfuJoinInfoDto, CoreError> {
        if self.is_kicked_room(&msg.room_id) {
            return Err(CoreError::from_code(CoreErrorCode::Forbidden));
        }
        {
            let mut mgr = self
                .manager
                .lock()
                .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
            if matches!(mgr.phase(), SfuSessionPhase::Idle | SfuSessionPhase::Ended) {
                *mgr = SfuSessionManager::new(ctx.local_user_id, ctx.local_device_id);
                let peer = if ctx.peer_hint.trim().is_empty() {
                    "peer"
                } else {
                    ctx.peer_hint.trim()
                };
                mgr.attach_active_p2p_call(&msg.call_id, peer)?;
            }
            let _effects = mgr.begin_make_before_break_upgrade(
                MakeBeforeBreakUpgradeInput {
                    call_id: msg.call_id.clone(),
                    room_id: msg.room_id.clone(),
                    signaling_endpoint: msg.sfu_signaling_endpoint.clone(),
                    call_join_token: SecretString::new(msg.call_join_token.clone()),
                    expires_in_secs: ctx.expires_in_secs,
                    can_publish: true,
                    can_screen_share: true,
                    participant_user_ids: msg.participant_user_ids.clone(),
                },
                ctx.now_ms,
            )?;
        }
        if let Ok(mut g) = self.active_p2p_call_id.lock() {
            *g = Some(msg.call_id.clone());
        }
        self.init_room_controllers(&msg.call_id, &msg.room_id, ctx.profile);
        let dto = SfuJoinInfoDto {
            call_id: msg.call_id.clone(),
            room_id: msg.room_id.clone(),
            sfu_endpoint: msg.sfu_signaling_endpoint.clone(),
            call_join_token: msg.call_join_token.clone(),
            expires_in_secs: ctx.expires_in_secs,
            participant_user_ids: msg.participant_user_ids.clone(),
            can_publish: true,
            can_screen_share: true,
            sframe_required: ctx.sframe_required,
        };
        if let Ok(mut g) = self.pending_upgrade.lock()
            && g.as_ref().is_some_and(|w| w.p2p_call_id == msg.call_id)
            && let Some(waiter) = g.take()
        {
            // Caller may already have dropped its upgrade waiter.
            let _ = waiter.tx.send(Ok(dto.clone()));
        }
        Ok(dto)
    }
}
