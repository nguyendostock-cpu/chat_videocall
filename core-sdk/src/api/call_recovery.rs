//! Post-WS-connect active call recovery & SFU room rejoin discovery (`api-design.md` §4.2.1).
//!
//! Fetches `GET /api/v1/calls/active` (read-only) after `ClientHello`/`ServerHello` and emits
//! `ACTIVE_CALL_RECOVERY`, `WS_RECONNECTED_DURING_CALL`, and `ACTIVE_SFU_ROOM_AVAILABLE`
//! on `watchCallEvents()` with zero FRB v2 signature changes.

use std::sync::Arc;

use chrono::Utc;
use serde_json::json;
use tracing::{debug, warn};

use crate::call_fsm::{CallCommand, CallMediaKind, CallState};
use crate::transport::{ActiveCallsResponse, ActiveP2pCallResponse, ActiveSfuRoomResponse};

use super::call_events::publish_call_signal;
use super::runtime::CoreRuntime;
use super::ws_connector::sync_ws_lifecycle;

/// Queries `GET /api/v1/calls/active` after WebSocket authentication and reconciles local call state.
pub(super) async fn sync_active_calls_after_ws_connect(runtime: &Arc<CoreRuntime>) {
    if *runtime.subscribe_shutdown().borrow() {
        return;
    }
    if runtime.current_user_id().is_none() || runtime.http().current_device_id().is_none() {
        return;
    }
    match runtime.http().get_active_calls().await {
        Ok(resp) => {
            apply_active_calls_response(runtime, resp, Utc::now().timestamp_millis()).await;
        }
        Err(err) => {
            warn!(
                target: "core_sdk::api::call_recovery",
                error_code = err.code().as_str(),
                "post-connect active calls recovery query failed"
            );
        }
    }
}

/// Reconciles a fetched [`ActiveCallsResponse`] against local `CallFsm` and `SfuRuntimeState`.
pub(super) async fn apply_active_calls_response(
    runtime: &Arc<CoreRuntime>,
    resp: ActiveCallsResponse,
    now_ms: i64,
) {
    if let Some(p2p) = resp.active_p2p_call {
        reconcile_active_p2p(runtime, p2p, now_ms).await;
    }
    reconcile_active_sfu_rooms(runtime, resp.active_sfu_rooms);
}

async fn reconcile_active_p2p(runtime: &Arc<CoreRuntime>, p2p: ActiveP2pCallResponse, now_ms: i64) {
    let local_state = runtime.call_state().current_state();
    if matches!(local_state, CallState::Idle | CallState::Ended) {
        let media_kind = parse_media_kind(&p2p.media_kind);
        let is_caller = p2p.role.eq_ignore_ascii_case("CALLER");
        let cmd = CallCommand::ResumeActiveCall {
            call_id: p2p.call_id.clone(),
            conversation_id: p2p.conversation_id.clone(),
            local_user_id: runtime.current_user_id().unwrap_or_default(),
            local_device_id: runtime.http().current_device_id().unwrap_or_default(),
            remote_user_id: p2p.peer_user_id.clone(),
            media_kind,
            is_caller,
            started_at_ms: p2p.started_at_ms,
            answered_at_ms: p2p.answered_at_ms,
            now_ms,
        };
        if let Err(err) = runtime.call_state().handle_command(cmd) {
            debug!(
                target: "core_sdk::api::call_recovery",
                error_code = ?err.code,
                "ResumeActiveCall skipped due to local FSM state"
            );
            return;
        }
        sync_ws_lifecycle(runtime).await;
        publish_call_signal(
            p2p.call_id,
            "ACTIVE_CALL_RECOVERY",
            &json!({
                "conversation_id": p2p.conversation_id,
                "peer_user_id": p2p.peer_user_id,
                "peer_display_name": p2p.peer_display_name,
                "media_kind": p2p.media_kind,
                "role": p2p.role,
                "phase": p2p.phase,
                "started_at_ms": p2p.started_at_ms,
                "answered_at_ms": p2p.answered_at_ms,
                "grace_remaining_secs": p2p.grace_remaining_secs,
            }),
        );
        return;
    }

    if runtime.call_state().active_fsm_call_id().as_deref() == Some(p2p.call_id.as_str()) {
        publish_call_signal(
            p2p.call_id,
            "WS_RECONNECTED_DURING_CALL",
            &json!({
                "phase": p2p.phase,
                "grace_remaining_secs": p2p.grace_remaining_secs,
            }),
        );
    }
}

fn reconcile_active_sfu_rooms(runtime: &CoreRuntime, rooms: Vec<ActiveSfuRoomResponse>) {
    let sfu = runtime.call_state().sfu();
    let eligible: Vec<ActiveSfuRoomResponse> = rooms
        .into_iter()
        .filter(|room| {
            room.participant_count > 0
                && !sfu.has_matching_room(&room.room_id)
                && !sfu.is_kicked_room(&room.room_id)
        })
        .collect();

    if !runtime
        .call_state()
        .should_emit_sfu_rooms_update(!eligible.is_empty())
    {
        return;
    }

    let call_id = eligible
        .first()
        .map(|room| room.room_id.clone())
        .unwrap_or_default();
    publish_call_signal(
        call_id,
        "ACTIVE_SFU_ROOM_AVAILABLE",
        &json!({ "rooms": eligible }),
    );
}

fn parse_media_kind(raw: &str) -> CallMediaKind {
    if raw.trim().eq_ignore_ascii_case("VIDEO") {
        CallMediaKind::Video
    } else {
        CallMediaKind::Audio
    }
}
