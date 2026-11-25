//! Inbound WebSocket `Call*` signaling bridge and outbound `CallEffect` executor (`WP-19b`).

use std::sync::Arc;

use serde_json::{Value, json};
use tracing::debug;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::call_fsm::{CallCommand, CallEffect, CallState};
use crate::transport::{ActiveTransportHandle, WsTransport as _};

use super::call_event_handlers::{handle_call_terminal_payload, handle_ws_invite};
use super::dto::CoreEvent;
use super::dto_calls::CallSignalEventDto;
use super::error::CoreError;
use super::event_bridge::publish_event;
use super::runtime::CoreRuntime;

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
    ws: &ActiveTransportHandle,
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
        wire_payload::Body::CallPeerReconnecting(recon) => {
            handle_ws_peer_reconnecting(runtime, recon, now_ms);
            true
        }
        other => handle_call_terminal_payload(runtime, other, now_ms).await,
    }
}

pub(super) fn apply_fsm_best_effort(runtime: &CoreRuntime, cmd: CallCommand) {
    if let Err(err) = runtime.call_state().handle_command(cmd) {
        debug!(
            target: "core_sdk::api::call_events",
            error = %err,
            "inbound call signal did not match active FSM state"
        );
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
    let transitioned_to_active =
        match runtime
            .call_state()
            .handle_command(CallCommand::ReceiveIceRestart {
                call_id: restart.call_id.clone(),
                sdp: restart.sdp_offer.clone(),
                is_answer: restart.is_answer,
                now_ms,
            }) {
            Ok(effects) => effects.iter().any(|eff| {
                matches!(
                    eff,
                    CallEffect::StateChanged {
                        to: CallState::Active,
                        ..
                    }
                )
            }),
            Err(err) => {
                debug!(
                    target: "core_sdk::api::call_events",
                    error = %err,
                    "inbound CallIceRestart did not match active FSM state"
                );
                false
            }
        };
    publish_call_signal(
        restart.call_id.clone(),
        "ICE_RESTART",
        &json!({
            "sdp": restart.sdp_offer,
            "is_answer": restart.is_answer,
        }),
    );
    if restart.is_answer && transitioned_to_active {
        publish_call_signal(restart.call_id, "MEDIA_CONNECTED", &json!({}));
    }
}

fn handle_ws_peer_reconnecting(
    runtime: &CoreRuntime,
    recon: proto::CallPeerReconnecting,
    now_ms: i64,
) {
    apply_fsm_best_effort(
        runtime,
        CallCommand::PeerReconnecting {
            call_id: recon.call_id.clone(),
            now_ms,
        },
    );
    publish_call_signal(
        recon.call_id,
        "PEER_RECONNECTING",
        &json!({
            "disconnected_user_id": recon.disconnected_user_id,
            "grace_timeout_secs": recon.grace_timeout_secs,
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
