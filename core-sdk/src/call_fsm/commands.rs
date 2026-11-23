//! Zero-PII [`CallCommand`] inputs and [`CallEffect`] outputs for the 1-1 P2P Call FSM.

use std::fmt;

use chat_proto::v1 as proto;

use super::ice_cache::NetworkRouteKind;
use super::types::{CallEndReason, CallMediaKind, CallMediaState, CallState};

/// Input event / command applied to [`super::fsm::CallFsm`] (Zero-PII `Debug` masks SDP & ICE).
#[derive(Clone, PartialEq, Eq)]
pub enum CallCommand {
    StartOutgoing {
        call_id: String,
        conversation_id: String,
        local_user_id: String,
        local_device_id: String,
        remote_user_id: String,
        media_kind: CallMediaKind,
        sdp_offer: String,
        now_ms: i64,
    },
    ReceiveIncomingInvite {
        call_id: String,
        conversation_id: String,
        local_user_id: String,
        local_device_id: String,
        caller_user_id: String,
        media_kind: CallMediaKind,
        sdp_offer: String,
        created_at_ms: i64,
        now_ms: i64,
    },
    ReceiveRinging {
        call_id: String,
        callee_device_id: String,
    },
    AcceptIncoming {
        call_id: String,
        sdp_answer: String,
        now_ms: i64,
    },
    ReceiveAnswer {
        call_id: String,
        callee_device_id: String,
        sdp_answer: String,
        now_ms: i64,
    },
    RejectIncoming {
        call_id: String,
        reason: CallEndReason,
        now_ms: i64,
    },
    CancelOutgoing {
        call_id: String,
        reason: CallEndReason,
        now_ms: i64,
    },
    ReceiveReject {
        call_id: String,
        reason: CallEndReason,
        now_ms: i64,
    },
    ReceiveCancel {
        call_id: String,
        reason: CallEndReason,
        now_ms: i64,
    },
    ReceiveBusy {
        call_id: String,
        now_ms: i64,
    },
    ReceiveTimeout {
        call_id: String,
        now_ms: i64,
    },
    ReceiveAnsweredElsewhere {
        call_id: String,
        winning_device_id: String,
        now_ms: i64,
    },
    MediaConnected {
        call_id: String,
        now_ms: i64,
    },
    MediaDisconnected {
        call_id: String,
        now_ms: i64,
    },
    NetworkChanged {
        call_id: String,
        route: NetworkRouteKind,
        sdp_offer: Option<String>,
        now_ms: i64,
    },
    ReceiveIceRestart {
        call_id: String,
        sdp: String,
        is_answer: bool,
        now_ms: i64,
    },
    SendIceCandidate {
        call_id: String,
        candidate: String,
        sdp_mid: String,
        sdp_mline_index: u32,
    },
    ReceiveIceCandidate {
        call_id: String,
        candidate: String,
        sdp_mid: String,
        sdp_mline_index: u32,
    },
    UpdateLocalMediaState {
        call_id: String,
        mic_muted: bool,
        camera_enabled: bool,
        screen_share_active: bool,
    },
    Hangup {
        call_id: String,
        reason: CallEndReason,
        now_ms: i64,
    },
    ReceiveHangup {
        call_id: String,
        reason: CallEndReason,
        now_ms: i64,
    },
    Tick {
        now_ms: i64,
    },
}

impl CallCommand {
    const fn variant_name(&self) -> &'static str {
        match self {
            Self::StartOutgoing { .. } => "StartOutgoing",
            Self::ReceiveIncomingInvite { .. } => "ReceiveIncomingInvite",
            Self::ReceiveRinging { .. } => "ReceiveRinging",
            Self::AcceptIncoming { .. } => "AcceptIncoming",
            Self::ReceiveAnswer { .. } => "ReceiveAnswer",
            Self::RejectIncoming { .. } => "RejectIncoming",
            Self::CancelOutgoing { .. } => "CancelOutgoing",
            Self::ReceiveReject { .. } => "ReceiveReject",
            Self::ReceiveCancel { .. } => "ReceiveCancel",
            Self::ReceiveBusy { .. } => "ReceiveBusy",
            Self::ReceiveTimeout { .. } => "ReceiveTimeout",
            Self::ReceiveAnsweredElsewhere { .. } => "ReceiveAnsweredElsewhere",
            Self::MediaConnected { .. } => "MediaConnected",
            Self::MediaDisconnected { .. } => "MediaDisconnected",
            Self::NetworkChanged { .. } => "NetworkChanged",
            Self::ReceiveIceRestart { .. } => "ReceiveIceRestart",
            Self::SendIceCandidate { .. } => "SendIceCandidate",
            Self::ReceiveIceCandidate { .. } => "ReceiveIceCandidate",
            Self::UpdateLocalMediaState { .. } => "UpdateLocalMediaState",
            Self::Hangup { .. } => "Hangup",
            Self::ReceiveHangup { .. } => "ReceiveHangup",
            Self::Tick { .. } => "Tick",
        }
    }

    fn call_id_opt(&self) -> Option<&str> {
        match self {
            Self::StartOutgoing { call_id, .. }
            | Self::ReceiveIncomingInvite { call_id, .. }
            | Self::ReceiveRinging { call_id, .. }
            | Self::AcceptIncoming { call_id, .. }
            | Self::ReceiveAnswer { call_id, .. }
            | Self::RejectIncoming { call_id, .. }
            | Self::CancelOutgoing { call_id, .. }
            | Self::ReceiveReject { call_id, .. }
            | Self::ReceiveCancel { call_id, .. }
            | Self::ReceiveBusy { call_id, .. }
            | Self::ReceiveTimeout { call_id, .. }
            | Self::ReceiveAnsweredElsewhere { call_id, .. }
            | Self::MediaConnected { call_id, .. }
            | Self::MediaDisconnected { call_id, .. }
            | Self::NetworkChanged { call_id, .. }
            | Self::ReceiveIceRestart { call_id, .. }
            | Self::SendIceCandidate { call_id, .. }
            | Self::ReceiveIceCandidate { call_id, .. }
            | Self::UpdateLocalMediaState { call_id, .. }
            | Self::Hangup { call_id, .. }
            | Self::ReceiveHangup { call_id, .. } => Some(call_id.as_str()),
            Self::Tick { .. } => None,
        }
    }
}

impl fmt::Debug for CallCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct(self.variant_name());
        if let Some(call_id) = self.call_id_opt() {
            s.field("call_id", &call_id);
        }
        if matches!(
            self,
            Self::StartOutgoing { .. }
                | Self::ReceiveIncomingInvite { .. }
                | Self::AcceptIncoming { .. }
                | Self::ReceiveAnswer { .. }
                | Self::NetworkChanged { .. }
                | Self::ReceiveIceRestart { .. }
        ) {
            s.field("sdp", &"[REDACTED]");
        }
        if matches!(
            self,
            Self::SendIceCandidate { .. } | Self::ReceiveIceCandidate { .. }
        ) {
            s.field("candidate", &"[REDACTED]");
        }
        s.finish_non_exhaustive()
    }
}

/// Side effect emitted by the pure [`super::fsm::CallFsm`] (Zero-PII `Debug` masks SDP & ICE).
#[derive(Clone, PartialEq)]
pub enum CallEffect {
    SendSignal(Box<proto::WirePayload>),
    StateChanged {
        call_id: String,
        from: CallState,
        to: CallState,
        reason: Option<CallEndReason>,
    },
    ApplyRemoteSdp {
        call_id: String,
        sdp: String,
        is_offer: bool,
    },
    AddRemoteIceCandidate {
        call_id: String,
        candidate: String,
        sdp_mid: String,
        sdp_mline_index: u32,
    },
    TriggerIceRestart {
        call_id: String,
    },
    ApplyMediaState {
        call_id: String,
        state: CallMediaState,
    },
    CleanupCallKit {
        call_id: String,
        reason: CallEndReason,
    },
    StaleIncomingDropped {
        call_id: String,
        age_ms: i64,
    },
    GlareResolved {
        winning_call_id: String,
        local_wins: bool,
    },
}

impl fmt::Debug for CallEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SendSignal(p) => f
                .debug_struct("SendSignal")
                .field("kind", &signal_body_kind(p.body.as_ref()))
                .finish(),
            Self::ApplyRemoteSdp {
                call_id, is_offer, ..
            } => f
                .debug_struct("ApplyRemoteSdp")
                .field("call_id", call_id)
                .field("sdp", &"[REDACTED]")
                .field("is_offer", is_offer)
                .finish(),
            Self::AddRemoteIceCandidate {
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
            other => fmt_non_sensitive_effect(other, f),
        }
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
        Some(_) => "OtherWirePayload([REDACTED])",
        None => "EmptyWirePayload",
    }
}
