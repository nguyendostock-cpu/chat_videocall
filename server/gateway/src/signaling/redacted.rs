//! Zero-PII `Debug` summary formatter for 1-1 call signaling wire payloads (`WP-15`, `HRK-G3-P2-03`).

use std::fmt;

use chat_proto::v1::wire_payload;

/// Zero-PII `Debug` wrapper for any signaling [`wire_payload::Body`] (redacts SDP & ICE IPs).
pub struct RedactedSignalSummary<'a>(pub &'a wire_payload::Body);

impl fmt::Debug for RedactedSignalSummary<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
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
            _ => f.write_str("UnsupportedCallSignal"),
        }
    }
}
