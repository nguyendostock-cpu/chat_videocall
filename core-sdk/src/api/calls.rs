//! Phase 2/3 Call Signaling (1-1 P2P) and SFU Control Plane FRB v2 stubs (`api-design.md` §4.2).
// FRB v2 requires owned parameters at the FFI boundary even for Phase 2/3 stubs.
#![allow(clippy::needless_pass_by_value)]

use super::dto_calls::{
    CallMediaKindDto, CallMediaStateDto, IceCandidateDto, IceServersConfigDto, SfuJoinInfoDto,
};
use super::error::CoreError;
use super::runtime::get_runtime;

/// Fetches ephemeral STUN/TURN HMAC ICE server credentials (Phase 2 stub, `US-018`).
pub fn get_ice_servers() -> Result<IceServersConfigDto, CoreError> {
    let _rt = get_runtime()?;
    Err(CoreError::phase_unimplemented())
}

/// Initiates a 1-1 P2P call invite with an SDP offer (Phase 2 stub, `US-017`).
pub fn call_start_1to1(
    conv_id: String,
    media_kind: CallMediaKindDto,
    sdp_offer: String,
) -> Result<String, CoreError> {
    let _ = media_kind;
    if conv_id.trim().is_empty() || sdp_offer.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let _rt = get_runtime()?;
    Err(CoreError::phase_unimplemented())
}

/// Answers an incoming 1-1 P2P call with an SDP answer (Phase 2 stub, `US-017`).
pub fn call_answer(call_id: String, sdp_answer: String) -> Result<(), CoreError> {
    if call_id.trim().is_empty() || sdp_answer.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let _rt = get_runtime()?;
    Err(CoreError::phase_unimplemented())
}

/// Rejects an incoming 1-1 P2P call with a reason code (Phase 2 stub, `US-017`).
pub fn call_reject(call_id: String, reason: String) -> Result<(), CoreError> {
    if call_id.trim().is_empty() || reason.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let _rt = get_runtime()?;
    Err(CoreError::phase_unimplemented())
}

/// Hangs up an active 1-1 or group call (Phase 2 stub, `US-017`).
pub fn call_hangup(call_id: String, reason: String) -> Result<(), CoreError> {
    if call_id.trim().is_empty() || reason.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let _rt = get_runtime()?;
    Err(CoreError::phase_unimplemented())
}

/// Sends a Trickle ICE candidate over WebSocket signaling (Phase 2 stub, `US-018`).
pub fn call_send_ice_candidate(
    call_id: String,
    candidate: IceCandidateDto,
) -> Result<(), CoreError> {
    if call_id.trim().is_empty() || candidate.candidate.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let _rt = get_runtime()?;
    Err(CoreError::phase_unimplemented())
}

/// Sends an ICE restart offer/answer after network handover (Phase 2 stub, `US-020`).
pub fn call_send_ice_restart(
    call_id: String,
    sdp: String,
    is_answer: bool,
) -> Result<(), CoreError> {
    let _ = is_answer;
    if call_id.trim().is_empty() || sdp.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let _rt = get_runtime()?;
    Err(CoreError::phase_unimplemented())
}

/// Broadcasts local call media track state (mute/camera/screen-share/audio-first fallback, Phase 2 stub).
pub fn call_update_media_state(call_id: String, state: CallMediaStateDto) -> Result<(), CoreError> {
    let _ = state;
    if call_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let _rt = get_runtime()?;
    Err(CoreError::phase_unimplemented())
}

/// Upgrades a 1-1 P2P call Make-Before-Break into a group SFU room (Phase 3 stub, `US-026`).
pub fn call_upgrade_to_sfu(
    call_id: String,
    invite_user_ids: Vec<String>,
) -> Result<SfuJoinInfoDto, CoreError> {
    if call_id.trim().is_empty() || invite_user_ids.is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let _rt = get_runtime()?;
    Err(CoreError::phase_unimplemented())
}

/// Sends a mediasoup-rs SFU control plane action (Phase 3 stub, `US-025`).
pub fn sfu_send_control(
    room_id: String,
    action: String,
    json_params: String,
) -> Result<String, CoreError> {
    if room_id.trim().is_empty() || action.trim().is_empty() || json_params.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let _rt = get_runtime()?;
    Err(CoreError::phase_unimplemented())
}

/// Updates visible producer IDs for Viewport-aware SFU subscription (Phase 3 stub, `US-027`).
pub fn sfu_update_viewport(
    room_id: String,
    visible_producer_ids: Vec<String>,
    is_app_minimized: bool,
) -> Result<(), CoreError> {
    let _ = (visible_producer_ids, is_app_minimized);
    if room_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let _rt = get_runtime()?;
    Err(CoreError::phase_unimplemented())
}
