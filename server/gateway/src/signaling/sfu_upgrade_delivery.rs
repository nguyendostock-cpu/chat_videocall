//! Outbound WS & push delivery helpers for P2P-to-SFU upgrades and clean rollback (`WP-24`).

use tracing::warn;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sfu_node::SfuMediaBackend;

use crate::modules::calls::{CallJoinTokenSigner, SignCallJoinTokenParams};
use crate::push::{CallCancelPushReason, CallCancelPushRequest, IncomingCallPushRequest};
use crate::ws::FramePriority;

use super::CallSignalingManager;
use super::outcomes::RelayTarget;
use super::relay::{call_cancel_payload, deliver_to_target};
use super::sfu_types::{PendingSfuUpgrade, UPGRADE_INVITE_SDP_MARKER};

impl CallSignalingManager {
    pub(super) async fn dispatch_third_party_invites(&self, upgrade: &PendingSfuUpgrade) {
        let proto_kind = match upgrade.media_kind {
            crate::push::CallPushMediaKind::Audio => proto::CallMediaKind::Audio,
            crate::push::CallPushMediaKind::Video => proto::CallMediaKind::Video,
        };
        let wire = proto::WirePayload {
            body: Some(wire_payload::Body::CallInvite(proto::CallInvite {
                call_id: upgrade.invite_call_id.clone(),
                conversation_id: upgrade.conversation_id.to_string(),
                caller_user_id: upgrade.initiator_user_id.to_string(),
                caller_device_id: upgrade.initiator_device_id.to_string(),
                media_kind: proto_kind as i32,
                sdp_offer: UPGRADE_INVITE_SDP_MARKER.to_owned(),
                created_at_ms: upgrade.created_at_ms,
            })),
        };
        for &invitee in &upgrade.pending_invitees {
            let _ = self
                .deps
                .ws
                .send_to_user(invitee, &wire, FramePriority::Control);
            let _ = self
                .deps
                .push
                .send_incoming_call(IncomingCallPushRequest {
                    call_id: upgrade.invite_call_id.clone(),
                    conversation_id: upgrade.conversation_id,
                    caller_user_id: upgrade.initiator_user_id,
                    caller_display_name: upgrade.initiator_display_name.clone(),
                    recipient_user_id: invitee,
                    media_kind: upgrade.media_kind,
                    created_at_ms: upgrade.created_at_ms,
                })
                .await;
        }
    }

    pub(super) async fn rollback_upgrade_after_sfu_error(
        &self,
        backend: &dyn SfuMediaBackend,
        candidate_room_id: &str,
        upgrade: &PendingSfuUpgrade,
        accepting_user_id: Uuid,
        reason_code: &str,
        now_ms: i64,
    ) {
        let rolled_back = {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.rollback_failed_upgrade(&upgrade.p2p_call_id)
        };
        if let Err(close_err) = backend.close_room(candidate_room_id).await {
            warn!(
                service = "gateway",
                room_id = %candidate_room_id,
                error = %close_err,
                "best-effort SFU rollback room close"
            );
        }
        let cancel_wire = call_cancel_payload(upgrade.invite_call_id.clone(), reason_code);
        let _ = self.deps.ws.send_to_device(
            upgrade.initiator_user_id,
            upgrade.initiator_device_id,
            &cancel_wire,
            FramePriority::Control,
        );
        let _ = self
            .deps
            .ws
            .send_to_user(accepting_user_id, &cancel_wire, FramePriority::Control);
        if let Some(pending) = rolled_back {
            for &uid in &pending.pending_invitees {
                let _ = self
                    .deps
                    .ws
                    .send_to_user(uid, &cancel_wire, FramePriority::Control);
                let _ = self
                    .deps
                    .push
                    .send_call_cancel(CallCancelPushRequest {
                        call_id: pending.invite_call_id.clone(),
                        conversation_id: pending.conversation_id,
                        caller_user_id: pending.initiator_user_id,
                        recipient_user_id: uid,
                        reason: CallCancelPushReason::Canceled,
                        exclude_device_id: None,
                        created_at_ms: now_ms,
                    })
                    .await;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn deliver_upgrade_to_all_peers(
        &self,
        room_id: &str,
        upgrade: &PendingSfuUpgrade,
        accepting_user_id: Uuid,
        accepting_device_id: Uuid,
        participants: &[String],
        signer: &CallJoinTokenSigner,
        endpoint: &str,
        ttl_secs: u64,
        now_unix_secs: i64,
    ) -> Result<(), AppError> {
        let targets = [
            (
                upgrade.p2p_call_id.as_str(),
                RelayTarget {
                    user_id: upgrade.caller_user_id,
                    device_id: Some(upgrade.caller_device_id),
                },
                upgrade.caller_device_id,
            ),
            (
                upgrade.p2p_call_id.as_str(),
                RelayTarget {
                    user_id: upgrade.callee_user_id,
                    device_id: upgrade.callee_device_id,
                },
                upgrade.callee_device_id.unwrap_or_else(Uuid::nil),
            ),
            (
                upgrade.invite_call_id.as_str(),
                RelayTarget {
                    user_id: accepting_user_id,
                    device_id: Some(accepting_device_id),
                },
                accepting_device_id,
            ),
        ];
        for (call_id, target, token_device_id) in targets {
            let wire = build_upgrade_wire(
                signer,
                room_id,
                call_id,
                target.user_id,
                token_device_id,
                endpoint,
                participants,
                ttl_secs,
                now_unix_secs,
            )?;
            deliver_to_target(&self.deps, target, &wire);
        }
        Ok(())
    }

    pub(super) fn send_upgrade_to_late_joiner(
        &self,
        room_id: &str,
        upgrade: &PendingSfuUpgrade,
        accepting_user_id: Uuid,
        accepting_device_id: Uuid,
    ) -> Result<(), AppError> {
        let sfu = self.require_sfu_upgrade_parts()?;
        let participants: Vec<String> = upgrade
            .participant_user_ids()
            .into_iter()
            .map(|id| id.to_string())
            .collect();
        let wire = build_upgrade_wire(
            sfu.signer.as_ref(),
            room_id,
            &upgrade.invite_call_id,
            accepting_user_id,
            accepting_device_id,
            &sfu.config.signaling_endpoint,
            &participants,
            sfu.config.join_token_ttl_secs,
            self.deps.clock.now_unix_secs(),
        )?;
        let _ = self.deps.ws.send_to_device(
            accepting_user_id,
            accepting_device_id,
            &wire,
            FramePriority::Control,
        );
        Ok(())
    }

    pub(super) async fn suppress_invitee_sibling_devices(
        &self,
        upgrade: &PendingSfuUpgrade,
        accepting_user_id: Uuid,
        winning_device_id: Uuid,
        now_ms: i64,
    ) {
        let elsewhere = proto::WirePayload {
            body: Some(wire_payload::Body::CallAnsweredElsewhere(
                proto::CallAnsweredElsewhere {
                    call_id: upgrade.invite_call_id.clone(),
                    winning_device_id: winning_device_id.to_string(),
                },
            )),
        };
        let _ = self.deps.ws.send_to_user_excluding_device(
            accepting_user_id,
            winning_device_id,
            &elsewhere,
            FramePriority::Control,
        );
        let _ = self
            .deps
            .push
            .send_call_cancel(CallCancelPushRequest {
                call_id: upgrade.invite_call_id.clone(),
                conversation_id: upgrade.conversation_id,
                caller_user_id: upgrade.initiator_user_id,
                recipient_user_id: accepting_user_id,
                reason: CallCancelPushReason::AnsweredElsewhere { winning_device_id },
                exclude_device_id: Some(winning_device_id),
                created_at_ms: now_ms,
            })
            .await;
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn notify_upgrade_reject(
        &self,
        invite_call_id: &str,
        initiator_user_id: Uuid,
        initiator_device_id: Uuid,
        declined_user_id: Uuid,
        declined_device_id: Uuid,
        reason: &str,
        now_ms: i64,
    ) {
        let reject_wire = proto::WirePayload {
            body: Some(wire_payload::Body::CallReject(proto::CallReject {
                call_id: invite_call_id.to_owned(),
                reason: reason.to_owned(),
            })),
        };
        let _ = self.deps.ws.send_to_device(
            initiator_user_id,
            initiator_device_id,
            &reject_wire,
            FramePriority::Control,
        );
        let sibling_cancel = call_cancel_payload(invite_call_id.to_owned(), reason);
        let _ = self.deps.ws.send_to_user_excluding_device(
            declined_user_id,
            declined_device_id,
            &sibling_cancel,
            FramePriority::Control,
        );
        let _ = self
            .deps
            .push
            .send_call_cancel(CallCancelPushRequest {
                call_id: invite_call_id.to_owned(),
                conversation_id: Uuid::nil(),
                caller_user_id: initiator_user_id,
                recipient_user_id: declined_user_id,
                reason: CallCancelPushReason::Rejected,
                exclude_device_id: Some(declined_device_id),
                created_at_ms: now_ms,
            })
            .await;
    }
}

#[allow(clippy::too_many_arguments)]
fn build_upgrade_wire(
    signer: &CallJoinTokenSigner,
    room_id: &str,
    call_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    endpoint: &str,
    participants: &[String],
    ttl_secs: u64,
    now_unix_secs: i64,
) -> Result<proto::WirePayload, AppError> {
    let token = signer.sign_join_token(&SignCallJoinTokenParams {
        room_id: room_id.to_owned(),
        user_id,
        device_id,
        can_publish: true,
        can_screen_share: true,
        now_unix_secs,
        ttl_secs,
    })?;
    Ok(proto::WirePayload {
        body: Some(wire_payload::Body::CallUpgradeToSfu(
            proto::CallUpgradeToSfu {
                call_id: call_id.to_owned(),
                room_id: room_id.to_owned(),
                sfu_signaling_endpoint: endpoint.to_owned(),
                call_join_token: token.expose().clone(),
                participant_user_ids: participants.to_vec(),
            },
        )),
    })
}
