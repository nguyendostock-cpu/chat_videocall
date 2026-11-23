//! Inbound WebSocket `Call*` signaling bridge and outbound `CallEffect` executor (`WP-19b`).

use std::sync::Arc;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use serde_json::{Value, json};
use tracing::debug;

use crate::call_fsm::{CallCommand, CallEffect, CallEndReason, CallMediaKind};
use crate::transport::{WsClientHandle, WsTransport as _};

use super::call_state::media_kind_wire_str;
use super::dto::CoreEvent;
use super::dto_calls::CallSignalEventDto;
use super::error::CoreError;
use super::event_bridge::publish_event;
use super::runtime::CoreRuntime;
use super::ws_connector::sync_ws_lifecycle;

/// Publishes a structured [`CallSignalEventDto`] onto the global [`CoreEvent`] bus.
pub(super) fn publish_call_signal(call_id: String, event_type: &str, payload: &Value) {
    publish_event(CoreEvent::CallSignalReceived {
        event: CallSignalEventDto {
            call_id,
            event_type: event_type.to_owned(),
            payload_json: payload.to_string(),
        },
    });
}

/// Dispatches all outbound [`CallEffect::SendSignal`] frames produced by `CallFsm` over WS.
pub(super) async fn execute_outbound_call_effects(
    ws: &WsClientHandle,
    effects: Vec<CallEffect>,
) -> Result<(), CoreError> {
    for effect in effects {
        if let CallEffect::SendSignal(payload) = effect {
            ws.send_fire_and_forget(*payload).await?;
        }
    }
    Ok(())
}

/// Processes server-pushed Phase 2 `Call*` WebSocket frames into `CallFsm` and `CoreEvent`.
///
/// Returns `true` if `body` was a handled call signaling frame.
pub(super) async fn handle_call_server_payload(
    runtime: &Arc<CoreRuntime>,
    body: wire_payload::Body,
    now_ms: i64,
) -> bool {
    match body {
        wire_payload::Body::CallInvite(inv) => {
            handle_ws_invite(runtime, inv, now_ms).await;
            true
        }
        wire_payload::Body::CallRinging(ring) => {
            handle_ws_ringing(runtime, ring);
            true
        }
        wire_payload::Body::CallAnswer(ans) => {
            handle_ws_answer(runtime, ans, now_ms);
            true
        }
        wire_payload::Body::CallIceCandidate(cand) => {
            handle_ws_ice_candidate(runtime, cand);
            true
        }
        wire_payload::Body::CallIceRestart(restart) => {
            handle_ws_ice_restart(runtime, restart, now_ms);
            true
        }
        wire_payload::Body::CallMediaStateUpdate(media) => {
            handle_ws_media_state(media);
            true
        }
        other => handle_call_terminal_payload(runtime, other, now_ms).await,
    }
}

fn handle_ws_ringing(runtime: &CoreRuntime, ring: proto::CallRinging) {
    apply_fsm_best_effort(
        runtime,
        CallCommand::ReceiveRinging {
            call_id: ring.call_id.clone(),
            callee_device_id: ring.callee_device_id.clone(),
        },
    );
    publish_call_signal(
        ring.call_id,
        "RINGING",
        &json!({ "callee_device_id": ring.callee_device_id }),
    );
}

fn handle_ws_answer(runtime: &CoreRuntime, ans: proto::CallAnswer, now_ms: i64) {
    apply_fsm_best_effort(
        runtime,
        CallCommand::ReceiveAnswer {
            call_id: ans.call_id.clone(),
            callee_device_id: ans.callee_device_id.clone(),
            sdp_answer: ans.sdp_answer.clone(),
            now_ms,
        },
    );
    publish_call_signal(
        ans.call_id.clone(),
        "ANSWER",
        &json!({
            "callee_device_id": ans.callee_device_id,
            "sdp_answer": ans.sdp_answer,
        }),
    );
    apply_fsm_best_effort(
        runtime,
        CallCommand::MediaConnected {
            call_id: ans.call_id.clone(),
            now_ms,
        },
    );
    publish_call_signal(ans.call_id, "MEDIA_CONNECTED", &json!({}));
}

fn handle_ws_ice_candidate(runtime: &CoreRuntime, cand: proto::CallIceCandidate) {
    apply_fsm_best_effort(
        runtime,
        CallCommand::ReceiveIceCandidate {
            call_id: cand.call_id.clone(),
            candidate: cand.candidate.clone(),
            sdp_mid: cand.sdp_mid.clone(),
            sdp_mline_index: cand.sdp_mline_index,
        },
    );
    publish_call_signal(
        cand.call_id,
        "ICE_CANDIDATE",
        &json!({
            "candidate": cand.candidate,
            "sdp_mid": cand.sdp_mid,
            "sdp_mline_index": cand.sdp_mline_index,
        }),
    );
}

fn handle_ws_ice_restart(runtime: &CoreRuntime, restart: proto::CallIceRestart, now_ms: i64) {
    apply_fsm_best_effort(
        runtime,
        CallCommand::ReceiveIceRestart {
            call_id: restart.call_id.clone(),
            sdp: restart.sdp_offer.clone(),
            is_answer: restart.is_answer,
            now_ms,
        },
    );
    publish_call_signal(
        restart.call_id,
        "ICE_RESTART",
        &json!({
            "sdp": restart.sdp_offer,
            "is_answer": restart.is_answer,
        }),
    );
}

fn handle_ws_media_state(media: proto::CallMediaStateUpdate) {
    publish_call_signal(
        media.call_id,
        "MEDIA_STATE_UPDATE",
        &json!({
            "mic_muted": media.mic_muted,
            "camera_enabled": media.camera_enabled,
            "screen_share_active": media.screen_share_active,
            "audio_first_fallback_active": media.audio_first_fallback_active,
        }),
    );
}

async fn handle_call_terminal_payload(
    runtime: &Arc<CoreRuntime>,
    body: wire_payload::Body,
    now_ms: i64,
) -> bool {
    let (cmd, call_id, event_type, payload) = match body {
        wire_payload::Body::CallReject(rej) => (
            CallCommand::ReceiveReject {
                call_id: rej.call_id.clone(),
                reason: CallEndReason::from_wire_str(&rej.reason),
                now_ms,
            },
            rej.call_id,
            "REJECT",
            json!({ "reason": rej.reason }),
        ),
        wire_payload::Body::CallCancel(cancel) => (
            CallCommand::ReceiveCancel {
                call_id: cancel.call_id.clone(),
                reason: CallEndReason::from_wire_str(&cancel.reason),
                now_ms,
            },
            cancel.call_id,
            "CANCEL",
            json!({ "reason": cancel.reason }),
        ),
        wire_payload::Body::CallHangup(hangup) => (
            CallCommand::ReceiveHangup {
                call_id: hangup.call_id.clone(),
                reason: CallEndReason::from_wire_str(&hangup.reason),
                now_ms,
            },
            hangup.call_id,
            "HANGUP",
            json!({ "reason": hangup.reason }),
        ),
        other => return handle_call_status_end_payload(runtime, other, now_ms).await,
    };
    finish_remote_call(runtime, cmd, call_id, event_type, &payload).await;
    true
}

async fn handle_call_status_end_payload(
    runtime: &Arc<CoreRuntime>,
    body: wire_payload::Body,
    now_ms: i64,
) -> bool {
    let (cmd, call_id, event_type, payload) = match body {
        wire_payload::Body::CallAnsweredElsewhere(ae) => {
            if is_local_device_winning_call(runtime, &ae.call_id, &ae.winning_device_id) {
                debug!(
                    target: "core_sdk::api::call_events",
                    call_id = %ae.call_id,
                    "ignored CallAnsweredElsewhere for local winning device"
                );
                return true;
            }
            (
                CallCommand::ReceiveAnsweredElsewhere {
                    call_id: ae.call_id.clone(),
                    winning_device_id: ae.winning_device_id.clone(),
                    now_ms,
                },
                ae.call_id,
                "ANSWERED_ELSEWHERE",
                json!({
                    "winning_device_id": ae.winning_device_id,
                    "reason": "ANSWERED_ELSEWHERE",
                }),
            )
        }
        wire_payload::Body::CallBusy(busy) => (
            CallCommand::ReceiveBusy {
                call_id: busy.call_id.clone(),
                now_ms,
            },
            busy.call_id,
            "BUSY",
            json!({ "reason": "BUSY" }),
        ),
        wire_payload::Body::CallTimeout(timeout) => (
            CallCommand::ReceiveTimeout {
                call_id: timeout.call_id.clone(),
                now_ms,
            },
            timeout.call_id,
            "TIMEOUT",
            json!({ "reason": "TIMEOUT" }),
        ),
        _ => return false,
    };
    finish_remote_call(runtime, cmd, call_id, event_type, &payload).await;
    true
}

async fn finish_remote_call(
    runtime: &CoreRuntime,
    cmd: CallCommand,
    call_id: String,
    event_type: &str,
    payload: &Value,
) {
    let reason = payload
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or(event_type);
    if super::sfu_bridge::try_handle_third_party_invite_terminal(
        runtime, &call_id, event_type, reason,
    ) {
        return;
    }
    apply_fsm_best_effort(runtime, cmd);
    sync_ws_lifecycle(runtime).await;
    publish_call_signal(call_id, event_type, payload);
}

async fn handle_ws_invite(runtime: &Arc<CoreRuntime>, inv: proto::CallInvite, now_ms: i64) {
    let media_kind = CallMediaKind::from_proto_i32(inv.media_kind);
    if runtime.call_state().is_incoming_ringing_for(&inv.call_id) {
        runtime
            .call_state()
            .update_remote_user_id_if_placeholder(&inv.call_id, &inv.caller_user_id);
    } else if !register_ws_invite(runtime, &inv, media_kind, now_ms).await {
        return;
    }

    let caller_display_name = runtime
        .storage()
        .reader()
        .get_user_cache(&inv.caller_user_id)
        .await
        .ok()
        .flatten()
        .map(|u| u.display_name);

    publish_call_signal(
        inv.call_id,
        "INCOMING_INVITE",
        &json!({
            "conversation_id": inv.conversation_id,
            "caller_user_id": inv.caller_user_id,
            "caller_device_id": inv.caller_device_id,
            "caller_display_name": caller_display_name,
            "media_kind": media_kind_wire_str(media_kind),
            "sdp_offer": inv.sdp_offer,
            "created_at_ms": inv.created_at_ms,
        }),
    );
}

async fn register_ws_invite(
    runtime: &CoreRuntime,
    inv: &proto::CallInvite,
    media_kind: CallMediaKind,
    now_ms: i64,
) -> bool {
    let cmd = CallCommand::ReceiveIncomingInvite {
        call_id: inv.call_id.clone(),
        conversation_id: inv.conversation_id.clone(),
        local_user_id: runtime.current_user_id().unwrap_or_default(),
        local_device_id: runtime.http().current_device_id().unwrap_or_default(),
        caller_user_id: inv.caller_user_id.clone(),
        media_kind,
        sdp_offer: inv.sdp_offer.clone(),
        created_at_ms: inv.created_at_ms,
        now_ms,
    };
    let Ok(effects) = runtime.call_state().handle_command(cmd) else {
        debug!(
            target: "core_sdk::api::call_events",
            call_id = %inv.call_id,
            "ignored inbound CallInvite due to local FSM state"
        );
        return false;
    };
    let suppressed = effects.iter().any(|e| {
        matches!(
            e,
            CallEffect::StaleIncomingDropped { .. }
                | CallEffect::GlareResolved {
                    local_wins: true,
                    ..
                }
        )
    });
    if suppressed {
        return false;
    }
    sync_ws_lifecycle(runtime).await;
    true
}

fn is_local_device_winning_call(
    runtime: &CoreRuntime,
    call_id: &str,
    winning_device_id: &str,
) -> bool {
    if winning_device_id.is_empty() {
        return false;
    }
    runtime
        .call_state()
        .is_local_device_winning(call_id, winning_device_id)
        || runtime.http().current_device_id().as_deref() == Some(winning_device_id)
}

fn apply_fsm_best_effort(runtime: &CoreRuntime, cmd: CallCommand) {
    if let Err(err) = runtime.call_state().handle_command(cmd) {
        debug!(
            target: "core_sdk::api::call_events",
            error = %err,
            "inbound call signal did not match active FSM state"
        );
    }
}
