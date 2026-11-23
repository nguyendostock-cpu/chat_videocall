//! P2P call termination handlers (`CallCancel` & `CallHangup`) for [`CallSignalingManager`].

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::push::CallCancelPushReason;
use crate::ws::{AuthenticatedSession, FramePriority};

use super::CallSignalingManager;
use super::relay::{call_cancel_payload, record_and_broadcast_call_event, send_cancel_push};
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
}
