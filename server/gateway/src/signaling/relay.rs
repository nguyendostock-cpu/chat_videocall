//! Control-priority WebSocket relay, Zero-PII push cancel, and `MESSAGE_TYPE_CALL_EVENT`
//! broadcast helpers for [`super::CallSignalingManager`] (`WP-15`).

use metrics::counter;
use tracing::warn;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::push::{CallCancelPushReason, CallCancelPushRequest, IncomingCallPushRequest};
use crate::ws::{AuthenticatedSession, FramePriority};

use super::domain::CallRegistry;
use super::manager::CallSignalingDeps;
use super::outcomes::{AnswerOutcome, RelayTarget, TerminateOutcome, TimeoutOutcome};
use super::types::{
    CallEventRecord, CallSession, DirectRoomInfo, ValidatedCallInvite, ValidatedIceCandidate,
    ValidatedIceRestart, parse_call_id,
};

pub(super) fn call_cancel_payload(call_id: String, reason: &str) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::CallCancel(proto::CallCancel {
            call_id,
            reason: reason.to_owned(),
        })),
    }
}

pub(super) fn deliver_to_target(
    deps: &CallSignalingDeps,
    target: RelayTarget,
    payload: &proto::WirePayload,
) {
    if let Some(device_id) = target.device_id {
        let _ = deps
            .ws
            .send_to_device(target.user_id, device_id, payload, FramePriority::Control);
    } else {
        let _ = deps
            .ws
            .send_to_user(target.user_id, payload, FramePriority::Control);
    }
}

pub(super) fn relay_ringing(
    deps: &CallSignalingDeps,
    registry: &CallRegistry,
    session: &AuthenticatedSession,
    raw: &proto::CallRinging,
) -> Result<Option<proto::WirePayload>, AppError> {
    let call_id = parse_call_id(&raw.call_id)?;
    let target = registry.apply_ringing(&call_id, session.user_id)?;
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::CallRinging(proto::CallRinging {
            call_id,
            callee_device_id: session.device_id.to_string(),
        })),
    };
    deliver_to_target(deps, target, &payload);
    Ok(None)
}

pub(super) fn relay_ice_candidate(
    deps: &CallSignalingDeps,
    registry: &CallRegistry,
    session: &AuthenticatedSession,
    raw: proto::CallIceCandidate,
) -> Result<Option<proto::WirePayload>, AppError> {
    let parsed = ValidatedIceCandidate::parse(raw)?;
    let target =
        registry.resolve_media_relay_target(&parsed.call_id, session.user_id, session.device_id)?;
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::CallIceCandidate(
            proto::CallIceCandidate {
                call_id: parsed.call_id,
                candidate: parsed.candidate.expose().clone(),
                sdp_mid: parsed.sdp_mid,
                sdp_mline_index: parsed.sdp_mline_index,
            },
        )),
    };
    deliver_to_target(deps, target, &payload);
    Ok(None)
}

pub(super) fn relay_ice_restart(
    deps: &CallSignalingDeps,
    registry: &mut CallRegistry,
    session: &AuthenticatedSession,
    raw: proto::CallIceRestart,
    now_ms: i64,
) -> Result<Option<proto::WirePayload>, AppError> {
    let parsed = ValidatedIceRestart::parse(raw)?;
    let target =
        registry.resolve_media_relay_target(&parsed.call_id, session.user_id, session.device_id)?;
    let _resumed =
        registry.mark_device_resumed(&parsed.call_id, session.user_id, session.device_id, now_ms);
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::CallIceRestart(proto::CallIceRestart {
            call_id: parsed.call_id,
            sdp_offer: parsed.sdp_offer.expose().clone(),
            is_answer: parsed.is_answer,
        })),
    };
    deliver_to_target(deps, target, &payload);
    Ok(None)
}

pub(super) fn relay_media_state(
    deps: &CallSignalingDeps,
    registry: &CallRegistry,
    session: &AuthenticatedSession,
    raw: &proto::CallMediaStateUpdate,
) -> Result<Option<proto::WirePayload>, AppError> {
    let call_id = parse_call_id(&raw.call_id)?;
    let target =
        registry.resolve_media_relay_target(&call_id, session.user_id, session.device_id)?;
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::CallMediaStateUpdate(
            proto::CallMediaStateUpdate {
                call_id,
                mic_muted: raw.mic_muted,
                camera_enabled: raw.camera_enabled,
                screen_share_active: raw.screen_share_active,
                audio_first_fallback_active: raw.audio_first_fallback_active,
            },
        )),
    };
    deliver_to_target(deps, target, &payload);
    Ok(None)
}

pub(super) async fn dispatch_accepted_invite(
    deps: &CallSignalingDeps,
    call: &CallSession,
    invite: &ValidatedCallInvite,
    room: &DirectRoomInfo,
) {
    let wire = proto::WirePayload {
        body: Some(wire_payload::Body::CallInvite(
            invite.to_wire_invite(call.caller_user_id, call.caller_device_id),
        )),
    };
    let _ = deps
        .ws
        .send_to_user(call.callee_user_id, &wire, FramePriority::Control);
    let _ = deps
        .push
        .send_incoming_call(IncomingCallPushRequest {
            call_id: call.call_id.clone(),
            conversation_id: call.conversation_id,
            caller_user_id: call.caller_user_id,
            caller_display_name: room.caller_display_name.clone(),
            recipient_user_id: call.callee_user_id,
            media_kind: call.media_kind,
            created_at_ms: call.created_at_ms,
        })
        .await;
}

pub(super) async fn dispatch_answered(
    deps: &CallSignalingDeps,
    outcome: AnswerOutcome,
    sdp_answer: String,
    now_ms: i64,
) {
    let answer_wire = proto::WirePayload {
        body: Some(wire_payload::Body::CallAnswer(proto::CallAnswer {
            call_id: outcome.call_id.clone(),
            callee_device_id: outcome.winning_device_id.to_string(),
            sdp_answer,
        })),
    };
    let _ = deps.ws.send_to_device(
        outcome.caller_user_id,
        outcome.caller_device_id,
        &answer_wire,
        FramePriority::Control,
    );
    let elsewhere = proto::WirePayload {
        body: Some(wire_payload::Body::CallAnsweredElsewhere(
            proto::CallAnsweredElsewhere {
                call_id: outcome.call_id.clone(),
                winning_device_id: outcome.winning_device_id.to_string(),
            },
        )),
    };
    let _ = deps.ws.send_to_user_excluding_device(
        outcome.callee_user_id,
        outcome.winning_device_id,
        &elsewhere,
        FramePriority::Control,
    );
    let _ = deps
        .push
        .send_call_cancel(CallCancelPushRequest {
            call_id: outcome.call_id,
            conversation_id: outcome.conversation_id,
            caller_user_id: outcome.caller_user_id,
            recipient_user_id: outcome.callee_user_id,
            reason: CallCancelPushReason::AnsweredElsewhere {
                winning_device_id: outcome.winning_device_id,
            },
            exclude_device_id: Some(outcome.winning_device_id),
            created_at_ms: now_ms,
        })
        .await;
}

pub(super) async fn cancel_replaced_glare_call(
    deps: &CallSignalingDeps,
    replaced: &CallSession,
    now_ms: i64,
) {
    let cancel_wire = call_cancel_payload(replaced.call_id.clone(), "GLARE_LOST");
    let _ = deps.ws.send_to_user(
        replaced.caller_user_id,
        &cancel_wire,
        FramePriority::Control,
    );
    let _ = deps.ws.send_to_user(
        replaced.callee_user_id,
        &cancel_wire,
        FramePriority::Control,
    );
    let _ = deps
        .push
        .send_call_cancel(CallCancelPushRequest {
            call_id: replaced.call_id.clone(),
            conversation_id: replaced.conversation_id,
            caller_user_id: replaced.caller_user_id,
            recipient_user_id: replaced.callee_user_id,
            reason: CallCancelPushReason::Canceled,
            exclude_device_id: None,
            created_at_ms: now_ms,
        })
        .await;
}

pub(super) async fn finalize_timeout(
    deps: &CallSignalingDeps,
    timeout: TimeoutOutcome,
    now_ms: i64,
) {
    counter!("call_signaling_timeout_total").increment(1);
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::CallTimeout(proto::CallTimeout {
            call_id: timeout.call_id.clone(),
        })),
    };
    let _ = deps
        .ws
        .send_to_user(timeout.caller_user_id, &payload, FramePriority::Control);
    let _ = deps
        .ws
        .send_to_user(timeout.callee_user_id, &payload, FramePriority::Control);
    let _ = deps
        .push
        .send_call_cancel(CallCancelPushRequest {
            call_id: timeout.call_id,
            conversation_id: timeout.conversation_id,
            caller_user_id: timeout.caller_user_id,
            recipient_user_id: timeout.callee_user_id,
            reason: CallCancelPushReason::Timeout,
            exclude_device_id: None,
            created_at_ms: now_ms,
        })
        .await;
    record_and_broadcast_call_event(
        deps,
        &timeout.record,
        timeout.caller_user_id,
        timeout.callee_user_id,
    )
    .await;
}

pub(super) async fn finalize_reject(
    deps: &CallSignalingDeps,
    outcome: &TerminateOutcome,
    actor_device_id: Uuid,
    reason: &str,
    now_ms: i64,
) {
    let reject_wire = proto::WirePayload {
        body: Some(wire_payload::Body::CallReject(proto::CallReject {
            call_id: outcome.call_id.clone(),
            reason: reason.to_owned(),
        })),
    };
    let _ = deps
        .ws
        .send_to_user(outcome.caller_user_id, &reject_wire, FramePriority::Control);
    let sibling_cancel = call_cancel_payload(outcome.call_id.clone(), reason);
    let _ = deps.ws.send_to_user_excluding_device(
        outcome.callee_user_id,
        actor_device_id,
        &sibling_cancel,
        FramePriority::Control,
    );
    send_cancel_push(
        deps,
        outcome,
        CallCancelPushReason::Rejected,
        Some(actor_device_id),
        now_ms,
    )
    .await;
    record_and_broadcast_call_event(
        deps,
        &outcome.record,
        outcome.caller_user_id,
        outcome.callee_user_id,
    )
    .await;
}

pub(super) async fn send_cancel_push(
    deps: &CallSignalingDeps,
    outcome: &TerminateOutcome,
    reason: CallCancelPushReason,
    exclude_device_id: Option<Uuid>,
    now_ms: i64,
) {
    let _ = deps
        .push
        .send_call_cancel(CallCancelPushRequest {
            call_id: outcome.call_id.clone(),
            conversation_id: outcome.conversation_id,
            caller_user_id: outcome.caller_user_id,
            recipient_user_id: outcome.callee_user_id,
            reason,
            exclude_device_id,
            created_at_ms: now_ms,
        })
        .await;
}

pub(super) async fn record_and_broadcast_call_event(
    deps: &CallSignalingDeps,
    record: &CallEventRecord,
    initiator_id: Uuid,
    peer_id: Uuid,
) {
    match deps.recorder.record_call_event(record).await {
        Ok(recorded) => {
            let deliver = recorded.to_message_deliver(record);
            let _ = deps
                .ws
                .send_to_user(initiator_id, &deliver, FramePriority::Normal);
            let _ = deps
                .ws
                .send_to_user(peer_id, &deliver, FramePriority::Normal);
        }
        Err(err) => {
            warn!(
                service = "gateway",
                conversation_id = %record.conversation_id,
                call_id = %record.call_id,
                error_code = err.error_code().as_str(),
                "failed to persist MESSAGE_TYPE_CALL_EVENT"
            );
        }
    }
}
