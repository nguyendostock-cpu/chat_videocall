//! Zero-PII `Debug` summary formatter for 1-1 P2P & Phase 3 SFU signaling payloads (`WP-15`, `WP-24`).

use std::fmt;

use chat_proto::v1::wire_payload;

/// Zero-PII `Debug` wrapper for any signaling [`wire_payload::Body`] (redacts SDP, ICE IPs, and tokens).
pub struct RedactedSignalSummary<'a>(pub &'a wire_payload::Body);

impl fmt::Debug for RedactedSignalSummary<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(res) = fmt_p2p_signal(self.0, f) {
            return res;
        }
        fmt_sfu_signal(self.0, f)
    }
}

fn fmt_p2p_signal(body: &wire_payload::Body, f: &mut fmt::Formatter<'_>) -> Option<fmt::Result> {
    let res = match body {
        wire_payload::Body::CallInvite(m) => f
            .debug_struct("CallInvite")
            .field("call_id", &m.call_id)
            .field("conversation_id", &m.conversation_id)
            .field("sdp_offer", &"[REDACTED]")
            .finish(),
        wire_payload::Body::CallRinging(m) => f
            .debug_struct("CallRinging")
            .field("call_id", &m.call_id)
            .finish(),
        wire_payload::Body::CallAnswer(m) => f
            .debug_struct("CallAnswer")
            .field("call_id", &m.call_id)
            .field("sdp_answer", &"[REDACTED]")
            .finish(),
        wire_payload::Body::CallReject(m) => f
            .debug_struct("CallReject")
            .field("call_id", &m.call_id)
            .finish(),
        wire_payload::Body::CallCancel(m) => f
            .debug_struct("CallCancel")
            .field("call_id", &m.call_id)
            .finish(),
        wire_payload::Body::CallHangup(m) => f
            .debug_struct("CallHangup")
            .field("call_id", &m.call_id)
            .finish(),
        wire_payload::Body::CallIceCandidate(m) => f
            .debug_struct("CallIceCandidate")
            .field("call_id", &m.call_id)
            .field("candidate", &"[REDACTED]")
            .finish(),
        wire_payload::Body::CallIceRestart(m) => f
            .debug_struct("CallIceRestart")
            .field("call_id", &m.call_id)
            .field("is_answer", &m.is_answer)
            .field("sdp_offer", &"[REDACTED]")
            .finish(),
        wire_payload::Body::CallMediaStateUpdate(m) => f
            .debug_struct("CallMediaStateUpdate")
            .field("call_id", &m.call_id)
            .field("mic_muted", &m.mic_muted)
            .field("camera_enabled", &m.camera_enabled)
            .finish(),
        wire_payload::Body::CallPeerReconnecting(m) => f
            .debug_struct("CallPeerReconnecting")
            .field("call_id", &m.call_id)
            .field("disconnected_user_id", &m.disconnected_user_id)
            .field("grace_timeout_secs", &m.grace_timeout_secs)
            .finish(),
        _ => return None,
    };
    Some(res)
}

fn fmt_sfu_signal(body: &wire_payload::Body, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match body {
        wire_payload::Body::CallInviteThirdParty(m) => f
            .debug_struct("CallInviteThirdParty")
            .field("call_id", &m.call_id)
            .field("invite_count", &m.invite_user_ids.len())
            .finish(),
        wire_payload::Body::CallUpgradeToSfu(m) => f
            .debug_struct("CallUpgradeToSfu")
            .field("call_id", &m.call_id)
            .field("room_id", &m.room_id)
            .field("call_join_token", &"[REDACTED]")
            .field("participant_count", &m.participant_user_ids.len())
            .finish(),
        wire_payload::Body::SfuControlRequest(m) => f
            .debug_struct("SfuControlRequest")
            .field("room_id", &m.room_id)
            .field("action", &m.action)
            .field("call_join_token", &"[REDACTED]")
            .field("json_params_len", &m.json_params.len())
            .finish(),
        wire_payload::Body::SfuControlResponse(m) => f
            .debug_struct("SfuControlResponse")
            .field("room_id", &m.room_id)
            .field("action", &m.action)
            .field("json_result_len", &m.json_result.len())
            .finish(),
        wire_payload::Body::SfuEvent(m) => f
            .debug_struct("SfuEvent")
            .field("room_id", &m.room_id)
            .field("event_type", &m.event_type)
            .field("json_payload_len", &m.json_payload.len())
            .finish(),
        wire_payload::Body::ReconnectMedia(m) => f
            .debug_struct("ReconnectMedia")
            .field("room_id", &m.room_id)
            .field("jitter_ms", &m.jitter_ms)
            .field("reason", &m.reason)
            .finish(),
        _ => f.write_str("UnsupportedCallSignal"),
    }
}
