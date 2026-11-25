//! Zero-PII `Debug` formatting helpers for [`super::commands::CallCommand`] and
//! [`super::commands::CallEffect`].

use std::fmt;

use chat_proto::v1 as proto;

use super::commands::{CallCommand, CallEffect};

pub(super) fn fmt_command_debug(cmd: &CallCommand, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let mut s = f.debug_struct(cmd.variant_name());
    if let Some(call_id) = cmd.call_id_opt() {
        s.field("call_id", &call_id);
    }
    if matches!(
        cmd,
        CallCommand::StartOutgoing { .. }
            | CallCommand::ReceiveIncomingInvite { .. }
            | CallCommand::AcceptIncoming { .. }
            | CallCommand::ReceiveAnswer { .. }
            | CallCommand::NetworkChanged { .. }
            | CallCommand::ReceiveIceRestart { .. }
    ) {
        s.field("sdp", &"[REDACTED]");
    }
    if matches!(
        cmd,
        CallCommand::SendIceCandidate { .. } | CallCommand::ReceiveIceCandidate { .. }
    ) {
        s.field("candidate", &"[REDACTED]");
    }
    if let CallCommand::BeginUpgradeToSfu { room_id, .. } = cmd {
        s.field("room_id", room_id);
        s.field("call_join_token", &"[REDACTED]");
    }
    s.finish_non_exhaustive()
}

pub(super) fn fmt_effect_debug(eff: &CallEffect, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match eff {
        CallEffect::SendSignal(p) => f
            .debug_struct("SendSignal")
            .field("kind", &signal_body_kind(p.body.as_ref()))
            .finish(),
        CallEffect::ApplyRemoteSdp {
            call_id, is_offer, ..
        } => f
            .debug_struct("ApplyRemoteSdp")
            .field("call_id", call_id)
            .field("sdp", &"[REDACTED]")
            .field("is_offer", is_offer)
            .finish(),
        CallEffect::AddRemoteIceCandidate {
            call_id,
            sdp_mid,
            sdp_mline_index,
            ..
        } => f
            .debug_struct("AddRemoteIceCandidate")
            .field("call_id", call_id)
            .field("candidate", &"[REDACTED]")
            .field("sdp_mid", sdp_mid)
            .field("sdp_mline_index", sdp_mline_index)
            .finish(),
        CallEffect::StartSfuParallelTransport {
            call_id,
            room_id,
            sfu_signaling_endpoint,
            participant_user_ids,
            ..
        } => f
            .debug_struct("StartSfuParallelTransport")
            .field("call_id", call_id)
            .field("room_id", room_id)
            .field("sfu_signaling_endpoint", sfu_signaling_endpoint)
            .field("call_join_token", &"[REDACTED]")
            .field("participant_count", &participant_user_ids.len())
            .finish(),
        other => fmt_non_sensitive_effect(other, f),
    }
}

fn fmt_non_sensitive_effect(eff: &CallEffect, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match eff {
        CallEffect::StateChanged {
            call_id,
            from,
            to,
            reason,
        } => f
            .debug_struct("StateChanged")
            .field("call_id", call_id)
            .field("from", from)
            .field("to", to)
            .field("reason", reason)
            .finish(),
        CallEffect::TriggerIceRestart { call_id } => f
            .debug_struct("TriggerIceRestart")
            .field("call_id", call_id)
            .finish(),
        CallEffect::ApplyMediaState { call_id, state } => f
            .debug_struct("ApplyMediaState")
            .field("call_id", call_id)
            .field("state", state)
            .finish(),
        CallEffect::CleanupCallKit { call_id, reason } => f
            .debug_struct("CleanupCallKit")
            .field("call_id", call_id)
            .field("reason", reason)
            .finish(),
        CallEffect::StaleIncomingDropped { call_id, age_ms } => f
            .debug_struct("StaleIncomingDropped")
            .field("call_id", call_id)
            .field("age_ms", age_ms)
            .finish(),
        CallEffect::GlareResolved {
            winning_call_id,
            local_wins,
        } => f
            .debug_struct("GlareResolved")
            .field("winning_call_id", winning_call_id)
            .field("local_wins", local_wins)
            .finish(),
        other => fmt_sfu_non_sensitive_effect(other, f),
    }
}

fn fmt_sfu_non_sensitive_effect(eff: &CallEffect, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match eff {
        CallEffect::CloseLegacyP2pConnection { call_id } => f
            .debug_struct("CloseLegacyP2pConnection")
            .field("call_id", call_id)
            .finish(),
        CallEffect::AbortSfuUpgrade {
            call_id,
            room_id,
            reason,
        } => f
            .debug_struct("AbortSfuUpgrade")
            .field("call_id", call_id)
            .field("room_id", room_id)
            .field("reason", reason)
            .finish(),
        CallEffect::ReconnectSfuMedia {
            call_id,
            room_id,
            jitter_ms,
            reason,
        } => f
            .debug_struct("ReconnectSfuMedia")
            .field("call_id", call_id)
            .field("room_id", room_id)
            .field("jitter_ms", jitter_ms)
            .field("reason", reason)
            .finish(),
        CallEffect::SfuMediaReconnected { call_id, room_id } => f
            .debug_struct("SfuMediaReconnected")
            .field("call_id", call_id)
            .field("room_id", room_id)
            .finish(),
        CallEffect::CloseSfuTransport { call_id, room_id } => f
            .debug_struct("CloseSfuTransport")
            .field("call_id", call_id)
            .field("room_id", room_id)
            .finish(),
        CallEffect::SfuPeerKicked {
            call_id,
            room_id,
            peer_user_id,
        } => f
            .debug_struct("SfuPeerKicked")
            .field("call_id", call_id)
            .field("room_id", room_id)
            .field("peer_user_id", peer_user_id)
            .finish(),
        _ => f.write_str("CallEffect([REDACTED])"),
    }
}

const fn signal_body_kind(body: Option<&proto::wire_payload::Body>) -> &'static str {
    use proto::wire_payload::Body;
    match body {
        Some(Body::CallInvite(_)) => "CallInvite([SDP REDACTED])",
        Some(Body::CallRinging(_)) => "CallRinging",
        Some(Body::CallAnswer(_)) => "CallAnswer([SDP REDACTED])",
        Some(Body::CallReject(_)) => "CallReject",
        Some(Body::CallCancel(_)) => "CallCancel",
        Some(Body::CallHangup(_)) => "CallHangup",
        Some(Body::CallIceCandidate(_)) => "CallIceCandidate([CANDIDATE REDACTED])",
        Some(Body::CallIceRestart(_)) => "CallIceRestart([SDP REDACTED])",
        Some(Body::CallMediaStateUpdate(_)) => "CallMediaStateUpdate",
        Some(Body::CallInviteThirdParty(_)) => "CallInviteThirdParty",
        Some(Body::CallUpgradeToSfu(_)) => "CallUpgradeToSfu([TOKEN REDACTED])",
        Some(Body::SfuControlRequest(_)) => "SfuControlRequest([TOKEN REDACTED])",
        Some(Body::SfuControlResponse(_)) => "SfuControlResponse",
        Some(Body::SfuEvent(_)) => "SfuEvent",
        Some(Body::ReconnectMedia(_)) => "ReconnectMedia",
        Some(Body::CallPeerReconnecting(_)) => "CallPeerReconnecting",
        Some(_) => "OtherWirePayload([REDACTED])",
        None => "EmptyWirePayload",
    }
}
