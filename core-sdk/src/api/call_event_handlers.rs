//! Inbound WebSocket `Call*` invite & terminal signaling handlers (`WP-19b`).

use std::sync::Arc;

use serde_json::{Value, json};
use tracing::debug;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::call_fsm::{CallCommand, CallEffect, CallEndReason, CallMediaKind};

use super::call_events::{apply_fsm_best_effort, publish_call_signal};
use super::call_state::media_kind_wire_str;
use super::runtime::CoreRuntime;
use super::ws_connector::sync_ws_lifecycle;

pub(super) async fn handle_ws_invite(
    runtime: &Arc<CoreRuntime>,
    inv: proto::CallInvite,
    now_ms: i64,
) {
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

pub(super) async fn handle_call_terminal_payload(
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
