//! Shared command builders and fixture constants for `call_fsm` unit tests.

use super::super::{CallCommand, CallFsm, CallMediaKind};

pub(super) const USER_LOW: &str = "00000000-0000-7000-8000-000000000001";
pub(super) const USER_HIGH: &str = "ffffffff-ffff-7fff-8fff-ffffffffffff";
pub(super) const SECRET_SDP: &str =
    "v=0\r\no=- 12345 2 IN IP4 203.0.113.42\r\na=ice-pwd:supersecretpwd";
pub(super) const SECRET_CAND: &str = "candidate:1 1 UDP 2122252543 198.51.100.77 54321 typ srflx";

pub(super) fn start_outgoing_cmd(
    call_id: &str,
    conv_id: &str,
    local_uid: &str,
    remote_uid: &str,
    kind: CallMediaKind,
    now_ms: i64,
) -> CallCommand {
    CallCommand::StartOutgoing {
        call_id: call_id.to_owned(),
        conversation_id: conv_id.to_owned(),
        local_user_id: local_uid.to_owned(),
        local_device_id: "dev-a".to_owned(),
        remote_user_id: remote_uid.to_owned(),
        media_kind: kind,
        sdp_offer: SECRET_SDP.to_owned(),
        now_ms,
    }
}

pub(super) fn incoming_cmd(
    call_id: &str,
    conv_id: &str,
    local_uid: &str,
    caller_uid: &str,
    created_at_ms: i64,
    now_ms: i64,
) -> CallCommand {
    CallCommand::ReceiveIncomingInvite {
        call_id: call_id.to_owned(),
        conversation_id: conv_id.to_owned(),
        local_user_id: local_uid.to_owned(),
        local_device_id: "dev-b".to_owned(),
        caller_user_id: caller_uid.to_owned(),
        media_kind: CallMediaKind::Audio,
        sdp_offer: SECRET_SDP.to_owned(),
        created_at_ms,
        now_ms,
    }
}

pub(super) fn establish_active_call(call_id: &str) -> CallFsm {
    let mut fsm = CallFsm::new();
    let _ = fsm
        .handle(start_outgoing_cmd(
            call_id,
            "conv-1",
            USER_LOW,
            USER_HIGH,
            CallMediaKind::Video,
            1_000,
        ))
        .expect("start");
    let _ = fsm
        .handle(CallCommand::ReceiveAnswer {
            call_id: call_id.to_owned(),
            callee_device_id: "dev-b".to_owned(),
            sdp_answer: "v=0 answer".to_owned(),
            now_ms: 1_500,
        })
        .expect("answer");
    let _ = fsm
        .handle(CallCommand::MediaConnected {
            call_id: call_id.to_owned(),
            now_ms: 2_000,
        })
        .expect("connected");
    fsm
}
