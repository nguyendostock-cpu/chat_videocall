//! 1-1 P2P Call Signaling frame routing into [`CallSignalingManager`] and Phase 3 SFU guards
//! (`WP-19a`, `US-017`).

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::signaling::CallSignalingManager;
use crate::ws::AuthenticatedSession;

/// Routes client-originated 1-1 P2P call signaling frames (`CallInvite`, `CallRinging`,
/// `CallAnswer`, `CallReject`, `CallCancel`, `CallHangup`, `CallIceCandidate`,
/// `CallIceRestart`, `CallMediaStateUpdate`) into [`CallSignalingManager`].
///
/// Server-originated P2P frames (`CallAnsweredElsewhere`, `CallBusy`, `CallTimeout`) and
/// Phase 3 SFU frames (`CallInviteThirdParty`, `CallUpgradeToSfu`, `Sfu*`) return explicit
/// `AppError::InvalidInput` errors.
pub(super) async fn dispatch_call_signal(
    session: &AuthenticatedSession,
    body: wire_payload::Body,
    call_signaling: &CallSignalingManager,
) -> Result<Option<proto::WirePayload>, AppError> {
    match body {
        wire_payload::Body::CallInvite(_)
        | wire_payload::Body::CallRinging(_)
        | wire_payload::Body::CallAnswer(_)
        | wire_payload::Body::CallReject(_)
        | wire_payload::Body::CallCancel(_)
        | wire_payload::Body::CallHangup(_)
        | wire_payload::Body::CallIceCandidate(_)
        | wire_payload::Body::CallIceRestart(_)
        | wire_payload::Body::CallMediaStateUpdate(_) => {
            call_signaling.handle_signal(session, body).await
        }
        wire_payload::Body::CallAnsweredElsewhere(_)
        | wire_payload::Body::CallBusy(_)
        | wire_payload::Body::CallTimeout(_) => Err(AppError::InvalidInput {
            message: "server-originated call signaling frame is not accepted from clients"
                .to_owned(),
        }),
        wire_payload::Body::CallInviteThirdParty(_)
        | wire_payload::Body::CallUpgradeToSfu(_)
        | wire_payload::Body::SfuControlRequest(_)
        | wire_payload::Body::SfuControlResponse(_)
        | wire_payload::Body::SfuEvent(_) => Err(AppError::InvalidInput {
            message: "phase_unimplemented: SFU group call signaling is scheduled for Phase 3"
                .to_owned(),
        }),
        _ => Err(AppError::InvalidInput {
            message: "unsupported signaling payload".to_owned(),
        }),
    }
}
