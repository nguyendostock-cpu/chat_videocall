//! P2P call termination & `20s` disconnect grace handlers (`CallCancel`, `CallHangup`,
//! `CallPeerReconnecting`, epoch-guarded orphan eviction) for [`CallSignalingManager`].

use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::push::CallCancelPushReason;
use crate::ws::{AuthenticatedSession, FramePriority};

use super::CallSignalingManager;
use super::outcomes::{ReconnectGraceStart, TerminateOutcome};
use super::relay::{
    call_cancel_payload, deliver_to_target, record_and_broadcast_call_event, send_cancel_push,
};
use super::types::{parse_call_id, sanitize_reason};

impl CallSignalingManager {
    pub(super) async fn handle_cancel(
        &self,
        session: &AuthenticatedSession,
        raw: &proto::CallCancel,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        let call_id = parse_call_id(&raw.call_id)?;
        let reason = sanitize_reason(&raw.reason, "CANCELED");
        let now_ms = self.deps.clock.now_unix_millis();
        let outcome = {
            let mut reg = self.lock_registry();
            reg.apply_cancel(&call_id, session.user_id, now_ms)?
        };
        let cancel_wire = call_cancel_payload(outcome.call_id.clone(), &reason);
        let _ =
            self.deps
                .ws
                .send_to_user(outcome.callee_user_id, &cancel_wire, FramePriority::Control);
        send_cancel_push(
            &self.deps,
            &outcome,
            CallCancelPushReason::Canceled,
            None,
            now_ms,
        )
        .await;
        record_and_broadcast_call_event(
            &self.deps,
            &outcome.record,
            outcome.caller_user_id,
            outcome.callee_user_id,
        )
        .await;
        Ok(None)
    }

    pub(super) async fn handle_hangup(
        &self,
        session: &AuthenticatedSession,
        raw: &proto::CallHangup,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        let call_id = parse_call_id(&raw.call_id)?;
        let reason = sanitize_reason(&raw.reason, "NORMAL");
        let now_ms = self.deps.clock.now_unix_millis();
        let outcome = {
            let mut reg = self.lock_registry();
            reg.apply_hangup(&call_id, session.user_id, now_ms)?
        };
        self.cancel_upgrade_on_p2p_hangup(&call_id, now_ms).await;
        let hangup_wire = proto::WirePayload {
            body: Some(wire_payload::Body::CallHangup(proto::CallHangup {
                call_id: outcome.call_id.clone(),
                reason,
            })),
        };
        let _ =
            self.deps
                .ws
                .send_to_user(outcome.peer_user_id, &hangup_wire, FramePriority::Control);
        if outcome.was_ringing {
            send_cancel_push(
                &self.deps,
                &outcome,
                CallCancelPushReason::Hangup,
                None,
                now_ms,
            )
            .await;
        }
        record_and_broadcast_call_event(
            &self.deps,
            &outcome.record,
            outcome.caller_user_id,
            outcome.callee_user_id,
        )
        .await;
        Ok(None)
    }

    /// Marks `(user_id, device_id)` as reconnecting if it owns an `Active` 1-1 P2P call and
    /// immediately delivers `CallPeerReconnecting` (`FramePriority::Control`) to the peer.
    #[must_use]
    pub fn begin_active_p2p_disconnect_grace(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        grace_timeout_secs: u32,
    ) -> Option<ReconnectGraceStart> {
        let now_ms = self.deps.clock.now_unix_millis();
        let start = {
            let mut reg = self.lock_registry();
            reg.mark_device_reconnecting(user_id, device_id, now_ms)?
        };
        let wire = proto::WirePayload {
            body: Some(wire_payload::Body::CallPeerReconnecting(
                proto::CallPeerReconnecting {
                    call_id: start.call_id.clone(),
                    disconnected_user_id: user_id.to_string(),
                    grace_timeout_secs,
                },
            )),
        };
        deliver_to_target(&self.deps, start.peer_relay_target, &wire);
        Some(start)
    }

    /// Evaluates the `20s` 4-tuple disconnect grace timer on `by_call_id` (`BLK-W5-03`),
    /// sending `CallHangup("PEER_DISCONNECTED")` and persisting `CALL_EVENT` when evicted.
    pub async fn evict_orphaned_p2p_by_epoch(
        &self,
        call_id: &str,
        user_id: Uuid,
        device_id: Uuid,
        captured_epoch: u64,
        device_online: bool,
    ) -> bool {
        let now_ms = self.deps.clock.now_unix_millis();
        let outcome = {
            let mut reg = self.lock_registry();
            reg.evict_orphaned_call_by_epoch(
                call_id,
                user_id,
                device_id,
                captured_epoch,
                device_online,
                now_ms,
            )
        };
        let Some(outcome) = outcome else {
            return false;
        };
        self.finalize_orphaned_p2p_outcome(outcome, now_ms).await;
        true
    }

    pub(super) async fn finalize_orphaned_p2p_outcome(
        &self,
        outcome: TerminateOutcome,
        now_ms: i64,
    ) {
        self.cancel_upgrade_on_p2p_hangup(&outcome.call_id, now_ms)
            .await;
        if outcome.was_ringing {
            let cancel_wire = call_cancel_payload(outcome.call_id.clone(), "PEER_DISCONNECTED");
            let _ = self.deps.ws.send_to_user(
                outcome.peer_user_id,
                &cancel_wire,
                FramePriority::Control,
            );
            send_cancel_push(
                &self.deps,
                &outcome,
                CallCancelPushReason::Canceled,
                None,
                now_ms,
            )
            .await;
        } else {
            let hangup_wire = proto::WirePayload {
                body: Some(wire_payload::Body::CallHangup(proto::CallHangup {
                    call_id: outcome.call_id.clone(),
                    reason: "PEER_DISCONNECTED".to_owned(),
                })),
            };
            let _ = self.deps.ws.send_to_user(
                outcome.peer_user_id,
                &hangup_wire,
                FramePriority::Control,
            );
        }
        record_and_broadcast_call_event(
            &self.deps,
            &outcome.record,
            outcome.caller_user_id,
            outcome.callee_user_id,
        )
        .await;
    }
}
