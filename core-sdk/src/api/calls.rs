//! Phase 2 Call Signaling (1-1 P2P) and Phase 3 SFU Control Plane FRB v2 APIs (`api-design.md` §4.2).
// FRB v2 requires owned parameters at the FFI boundary.
#![allow(clippy::needless_pass_by_value)]

use chrono::Utc;
use serde_json::json;
use tracing::debug;
use uuid::Uuid;

use crate::call_fsm::{
    CallCommand, CallEndReason, CallState, build_ice_restart_frame, is_stale_incoming_call,
};
use crate::transport::WsTransport as _;

use super::call_events::{execute_outbound_call_effects, publish_call_signal};
use super::call_state::{media_kind_wire_str, to_fsm_media_kind};
use super::dto_calls::{
    CallMediaKindDto, CallMediaStateDto, IceCandidateDto, IceServersConfigDto, SfuJoinInfoDto,
};
use super::error::{CoreError, CoreErrorCode};
use super::phase4_telemetry::hydrate_preferred_region_meta;
use super::runtime::get_runtime;
use super::sfu_bridge;
use super::ws_connector::sync_ws_lifecycle;

const PENDING_WS_OFFER_SENTINEL: &str = "pending-ws-offer";

/// Fetches ephemeral STUN/TURN HMAC ICE server credentials with proactive `80%` TTL cache
/// auto-refresh (`GET /api/v1/calls/ice-servers[?region=]`, `US-018`, `US-037`, `US-044`).
pub async fn get_ice_servers() -> Result<IceServersConfigDto, CoreError> {
    let rt = get_runtime()?;
    hydrate_preferred_region_meta(&rt).await;
    let preferred_region = rt.phase4().preferred_region();
    let now_ms = Utc::now().timestamp_millis();
    let (cached, needs_refresh) = rt.call_state().inspect_ice_cache(now_ms)?;
    if !needs_refresh && let Some(valid) = cached {
        return Ok(valid);
    }

    match rt
        .http()
        .get_ice_servers_for_region(preferred_region.as_deref())
        .await
    {
        Ok(resp) => {
            if let Some(ref active) = resp.selected_region {
                rt.phase4()
                    .record_active_media_region(active.clone(), resp.failover_applied);
            }
            rt.call_state().store_ice_servers(resp, now_ms)
        }
        Err(err) => {
            if let Some(valid) = cached {
                return Ok(valid);
            }
            Err(CoreError::from(err))
        }
    }
}

/// Initiates a 1-1 P2P call invite with an SDP offer (`US-017`).
pub async fn call_start_1to1(
    conv_id: String,
    media_kind: CallMediaKindDto,
    sdp_offer: String,
) -> Result<String, CoreError> {
    if conv_id.trim().is_empty() || sdp_offer.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let ws = require_active_ws(&rt).await?;
    let call_id = Uuid::now_v7().to_string();
    let now_ms = Utc::now().timestamp_millis();
    let effects = rt.call_state().handle_command(CallCommand::StartOutgoing {
        call_id: call_id.clone(),
        conversation_id: conv_id,
        local_user_id: rt.current_user_id().unwrap_or_default(),
        local_device_id: rt.http().current_device_id().unwrap_or_default(),
        remote_user_id: String::new(),
        media_kind: to_fsm_media_kind(media_kind),
        sdp_offer,
        now_ms,
    })?;
    if let Err(err) = execute_outbound_call_effects(&ws, effects).await {
        rt.call_state().reset_all();
        return Err(err);
    }
    sync_ws_lifecycle(&rt).await;
    Ok(call_id)
}

/// Answers an incoming 1-1 P2P call with an SDP answer (`US-017`).
pub async fn call_answer(call_id: String, sdp_answer: String) -> Result<(), CoreError> {
    if call_id.trim().is_empty() || sdp_answer.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let ws = require_active_ws(&rt).await?;
    let now_ms = Utc::now().timestamp_millis();
    let effects = rt
        .call_state()
        .handle_command(CallCommand::AcceptIncoming {
            call_id: call_id.clone(),
            sdp_answer,
            now_ms,
        })?;
    execute_outbound_call_effects(&ws, effects).await?;
    if let Err(err) = rt.call_state().handle_command(CallCommand::MediaConnected {
        call_id: call_id.clone(),
        now_ms,
    }) {
        debug!(
            target: "core_sdk::api::calls",
            error_code = ?err.code,
            "MediaConnected transition skipped after call_answer"
        );
    }
    publish_call_signal(call_id, "MEDIA_CONNECTED", &json!({}));
    sync_ws_lifecycle(&rt).await;
    Ok(())
}

/// Rejects an incoming 1-1 P2P call with a reason code (`US-017`).
pub async fn call_reject(call_id: String, reason: String) -> Result<(), CoreError> {
    if call_id.trim().is_empty() || reason.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let ws = require_active_ws(&rt).await?;
    let now_ms = Utc::now().timestamp_millis();
    let effects = rt
        .call_state()
        .handle_command(CallCommand::RejectIncoming {
            call_id,
            reason: CallEndReason::from_wire_str(&reason),
            now_ms,
        })?;
    execute_outbound_call_effects(&ws, effects).await?;
    sync_ws_lifecycle(&rt).await;
    Ok(())
}

/// Hangs up (or cancels if still outgoing ringing) an active 1-1 P2P call (`US-017`).
pub async fn call_hangup(call_id: String, reason: String) -> Result<(), CoreError> {
    if call_id.trim().is_empty() || reason.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let ws = require_active_ws(&rt).await?;
    let now_ms = Utc::now().timestamp_millis();
    let end_reason = CallEndReason::from_wire_str(&reason);
    let cmd = if rt.call_state().current_state() == CallState::OutgoingRinging
        && end_reason == CallEndReason::Canceled
    {
        CallCommand::CancelOutgoing {
            call_id,
            reason: end_reason,
            now_ms,
        }
    } else {
        CallCommand::Hangup {
            call_id,
            reason: end_reason,
            now_ms,
        }
    };
    let effects = rt.call_state().handle_command(cmd)?;
    execute_outbound_call_effects(&ws, effects).await?;
    sync_ws_lifecycle(&rt).await;
    Ok(())
}

/// Sends a Trickle ICE candidate over WebSocket signaling (`US-018`).
pub async fn call_send_ice_candidate(
    call_id: String,
    candidate: IceCandidateDto,
) -> Result<(), CoreError> {
    if call_id.trim().is_empty() || candidate.candidate.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let ws = require_active_ws(&rt).await?;
    let effects = rt
        .call_state()
        .handle_command(CallCommand::SendIceCandidate {
            call_id,
            candidate: candidate.candidate,
            sdp_mid: candidate.sdp_mid,
            sdp_mline_index: candidate.sdp_mline_index,
        })?;
    execute_outbound_call_effects(&ws, effects).await
}

/// Sends an ICE restart offer/answer after Wi-Fi <-> Cellular handover (`US-020`).
pub async fn call_send_ice_restart(
    call_id: String,
    sdp: String,
    is_answer: bool,
) -> Result<(), CoreError> {
    if call_id.trim().is_empty() || sdp.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let ws = require_active_ws(&rt).await?;
    rt.call_state().ensure_live_call(&call_id)?;
    let frame = build_ice_restart_frame(&call_id, sdp, is_answer);
    ws.send_fire_and_forget(frame).await?;
    if is_answer {
        let now_ms = Utc::now().timestamp_millis();
        if let Err(err) = rt.call_state().handle_command(CallCommand::MediaConnected {
            call_id: call_id.clone(),
            now_ms,
        }) {
            debug!(
                target: "core_sdk::api::calls",
                error_code = ?err.code,
                "MediaConnected transition skipped after call_send_ice_restart answer"
            );
        }
        publish_call_signal(call_id, "MEDIA_CONNECTED", &json!({}));
    }
    Ok(())
}

/// Broadcasts local call media track state (mute/camera/screen-share/audio-first fallback, `US-019`).
pub async fn call_update_media_state(
    call_id: String,
    state: CallMediaStateDto,
) -> Result<(), CoreError> {
    if call_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let ws = require_active_ws(&rt).await?;
    let screen_active = state.screen_share_active;
    if rt.call_state().active_p2p_peer(&call_id).is_ok() {
        let effects = rt
            .call_state()
            .apply_media_state_with_fallback(call_id, state)?;
        rt.call_state().sfu().sync_screen_share_state(screen_active);
        return execute_outbound_call_effects(&ws, effects).await;
    }
    if rt.call_state().sfu().has_matching_room(&call_id) {
        rt.call_state().sfu().sync_screen_share_state(screen_active);
        return Ok(());
    }
    Err(CoreError::from_code(CoreErrorCode::Conflict))
}

/// Handles an incoming `PushKit` / FCM call wake payload, dropping stale pushes `> 45_000 ms`,
/// loading the incoming invite into `CallFsm`, and emitting a `CoreEvent` (`US-021`, `US-022`).
pub async fn handle_incoming_call_push(
    call_id: String,
    conversation_id: String,
    caller_user_id: String,
    caller_display_name: String,
    media_kind: CallMediaKindDto,
    created_at_ms: i64,
    sdp_offer: Option<String>,
) -> Result<(), CoreError> {
    if call_id.trim().is_empty()
        || conversation_id.trim().is_empty()
        || caller_user_id.trim().is_empty()
    {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let now_ms = Utc::now().timestamp_millis();
    if is_stale_incoming_call(created_at_ms, now_ms) {
        let age_ms = now_ms.saturating_sub(created_at_ms);
        publish_call_signal(call_id, "STALE_DROPPED", &json!({ "age_ms": age_ms }));
        return Ok(());
    }

    let fsm_kind = to_fsm_media_kind(media_kind);
    let effective_sdp = sdp_offer
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| PENDING_WS_OFFER_SENTINEL.to_owned(), str::to_owned);

    if rt.call_state().is_incoming_ringing_for(&call_id) {
        rt.call_state()
            .update_remote_user_id_if_placeholder(&call_id, &caller_user_id);
    } else {
        let _ = rt
            .call_state()
            .handle_command(CallCommand::ReceiveIncomingInvite {
                call_id: call_id.clone(),
                conversation_id: conversation_id.clone(),
                local_user_id: rt.current_user_id().unwrap_or_default(),
                local_device_id: rt.http().current_device_id().unwrap_or_default(),
                caller_user_id: caller_user_id.clone(),
                media_kind: fsm_kind,
                sdp_offer: effective_sdp,
                created_at_ms,
                now_ms,
            })?;
    }

    sync_ws_lifecycle(&rt).await;
    publish_call_signal(
        call_id,
        "INCOMING_INVITE",
        &json!({
            "conversation_id": conversation_id,
            "caller_user_id": caller_user_id,
            "caller_display_name": caller_display_name,
            "media_kind": media_kind_wire_str(fsm_kind),
            "sdp_offer": sdp_offer,
            "created_at_ms": created_at_ms,
        }),
    );
    Ok(())
}

/// Joins or starts an SFU group call (`3..=16` participants, `POST /calls/{conv_id}/sfu-token`, `US-025`).
pub async fn call_join_group_sfu(
    conversation_id: String,
    video_enabled: bool,
) -> Result<SfuJoinInfoDto, CoreError> {
    sfu_bridge::join_group_sfu(conversation_id, video_enabled).await
}

/// Leaves the active SFU group call room and releases its local transport/viewport state (`US-025`).
pub async fn call_leave_group_sfu(room_id: String) -> Result<(), CoreError> {
    sfu_bridge::leave_group_sfu(room_id).await
}

/// Upgrades a 1-1 P2P call Make-Before-Break into a group SFU room (`US-026`).
pub async fn call_upgrade_to_sfu(
    call_id: String,
    invite_user_ids: Vec<String>,
) -> Result<SfuJoinInfoDto, CoreError> {
    sfu_bridge::upgrade_to_sfu(call_id, invite_user_ids).await
}

/// Sends a mediasoup-rs SFU control plane action (`JOIN` .. `CLOSE_PRODUCER`, `US-025`, `LOW-G3-P3-01`).
pub async fn sfu_send_control(
    room_id: String,
    action: String,
    json_params: String,
) -> Result<String, CoreError> {
    sfu_bridge::send_control(room_id, action, json_params).await
}

/// Closes a single local SFU producer mid-call (`CLOSE_PRODUCER`) without leaving the room (`LOW-G3-P3-01`).
pub async fn sfu_close_producer(room_id: String, producer_id: String) -> Result<(), CoreError> {
    sfu_bridge::close_producer(room_id, producer_id).await
}

/// Updates visible producer IDs with `250 ms` debounce for Viewport-aware SFU subscription (`US-027`).
pub async fn sfu_update_viewport(
    room_id: String,
    visible_producer_ids: Vec<String>,
    is_app_minimized: bool,
) -> Result<(), CoreError> {
    sfu_bridge::update_viewport(room_id, visible_producer_ids, is_app_minimized).await
}

pub(super) async fn require_active_ws(
    rt: &super::runtime::CoreRuntime,
) -> Result<crate::transport::ActiveTransportHandle, CoreError> {
    rt.current_ws()
        .await
        .ok_or_else(|| CoreError::from_code(CoreErrorCode::ServiceUnavailable))
}
