//! Zero-PII [`CallCommand`] inputs and [`CallEffect`] outputs for the 1-1 P2P & SFU Call FSM.

use std::fmt;

use chat_proto::v1 as proto;

use super::command_fmt::{fmt_command_debug, fmt_effect_debug};
use super::ice_cache::NetworkRouteKind;
use super::types::{CallEndReason, CallMediaKind, CallMediaState, CallState};

/// Input event / command applied to [`super::fsm::CallFsm`] (Zero-PII `Debug` masks SDP, ICE & tokens).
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
    ResumeActiveCall {
        call_id: String,
        conversation_id: String,
        local_user_id: String,
        local_device_id: String,
        remote_user_id: String,
        media_kind: CallMediaKind,
        is_caller: bool,
        started_at_ms: i64,
        answered_at_ms: i64,
        now_ms: i64,
    },
    PeerReconnecting {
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
    BeginUpgradeToSfu {
        call_id: String,
        room_id: String,
        sfu_signaling_endpoint: String,
        call_join_token: String,
        participant_user_ids: Vec<String>,
        now_ms: i64,
    },
    SfuMediaReady {
        call_id: String,
        room_id: String,
        now_ms: i64,
    },
    FailSfuUpgrade {
        call_id: String,
        room_id: String,
        reason: String,
        now_ms: i64,
    },
    ReconnectMedia {
        call_id: String,
        room_id: String,
        jitter_ms: u32,
        reason: String,
        now_ms: i64,
    },
    PeerKicked {
        call_id: String,
        room_id: String,
        peer_user_id: String,
        now_ms: i64,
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
    pub(super) const fn variant_name(&self) -> &'static str {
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
            Self::ResumeActiveCall { .. } => "ResumeActiveCall",
            Self::PeerReconnecting { .. } => "PeerReconnecting",
            Self::NetworkChanged { .. } => "NetworkChanged",
            Self::ReceiveIceRestart { .. } => "ReceiveIceRestart",
            Self::SendIceCandidate { .. } => "SendIceCandidate",
            Self::ReceiveIceCandidate { .. } => "ReceiveIceCandidate",
            Self::UpdateLocalMediaState { .. } => "UpdateLocalMediaState",
            Self::BeginUpgradeToSfu { .. } => "BeginUpgradeToSfu",
            Self::SfuMediaReady { .. } => "SfuMediaReady",
            Self::FailSfuUpgrade { .. } => "FailSfuUpgrade",
            Self::ReconnectMedia { .. } => "ReconnectMedia",
            Self::PeerKicked { .. } => "PeerKicked",
            Self::Hangup { .. } => "Hangup",
            Self::ReceiveHangup { .. } => "ReceiveHangup",
            Self::Tick { .. } => "Tick",
        }
    }

    pub(super) fn call_id_opt(&self) -> Option<&str> {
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
            | Self::ResumeActiveCall { call_id, .. }
            | Self::PeerReconnecting { call_id, .. }
            | Self::NetworkChanged { call_id, .. }
            | Self::ReceiveIceRestart { call_id, .. }
            | Self::SendIceCandidate { call_id, .. }
            | Self::ReceiveIceCandidate { call_id, .. }
            | Self::UpdateLocalMediaState { call_id, .. }
            | Self::BeginUpgradeToSfu { call_id, .. }
            | Self::SfuMediaReady { call_id, .. }
            | Self::FailSfuUpgrade { call_id, .. }
            | Self::ReconnectMedia { call_id, .. }
            | Self::PeerKicked { call_id, .. }
            | Self::Hangup { call_id, .. }
            | Self::ReceiveHangup { call_id, .. } => Some(call_id.as_str()),
            Self::Tick { .. } => None,
        }
    }
}

impl fmt::Debug for CallCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt_command_debug(self, f)
    }
}

/// Side effect emitted by [`super::fsm::CallFsm`] (Zero-PII `Debug` masks SDP, ICE & tokens).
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
    StartSfuParallelTransport {
        call_id: String,
        room_id: String,
        sfu_signaling_endpoint: String,
        call_join_token: String,
        participant_user_ids: Vec<String>,
    },
    CloseLegacyP2pConnection {
        call_id: String,
    },
    AbortSfuUpgrade {
        call_id: String,
        room_id: String,
        reason: String,
    },
    ReconnectSfuMedia {
        call_id: String,
        room_id: String,
        jitter_ms: u32,
        reason: String,
    },
    SfuMediaReconnected {
        call_id: String,
        room_id: String,
    },
    CloseSfuTransport {
        call_id: String,
        room_id: String,
    },
    SfuPeerKicked {
        call_id: String,
        room_id: String,
        peer_user_id: String,
    },
}

impl fmt::Debug for CallEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt_effect_debug(self, f)
    }
}
