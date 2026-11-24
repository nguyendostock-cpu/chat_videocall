//! Inbound WebSocket handlers for `CallUpgradeToSfu`, `SfuEvent`, `ReconnectMedia`, and upgrade rejections.

use std::sync::Arc;
use std::time::Duration;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use serde_json::json;

use crate::call_fsm::CallCommand;
use crate::sfu::{MAX_CALL_JOIN_TOKEN_TTL_SECS, SfuControlActionKind};
use crate::transport::WsTransport as _;

use super::dto::CoreEvent;
use super::error::{CoreError, CoreErrorCode};
use super::event_bridge::publish_event;
use super::phase4_e2ee_ops::hydrate_conv_e2ee_meta;
use super::runtime::CoreRuntime;
use super::sfu_bridge::viewport_profile;
use super::sfu_media_sync::{
    consume_active_producers, ensure_producer_consumed, parse_producer_json,
    restore_send_media_after_reconnect,
};
use super::sfu_state::UpgradeToSfuCtx;
use super::sfu_viewport_state::ReconnectMediaCompletion;
use super::ws_connector::sync_ws_lifecycle;

pub(super) async fn handle_call_upgrade_to_sfu(
    rt: &Arc<CoreRuntime>,
    msg: proto::CallUpgradeToSfu,
    now_ms: i64,
) {
    let peer_hint = rt
        .call_state()
        .active_p2p_peer(&msg.call_id)
        .map_or_else(|_| "peer".to_owned(), |(peer, _)| peer);
    let sframe_required = match rt.call_state().active_p2p_conversation_id(&msg.call_id) {
        Some(conv_id) => {
            hydrate_conv_e2ee_meta(rt, &conv_id).await;
            rt.phase4().get_conv_e2ee(&conv_id).sframe_enabled
        }
        None => false,
    };
    let user_id = rt.current_user_id().unwrap_or_default();
    let device_id = rt.http().current_device_id().unwrap_or_default();
    let Ok(dto) = rt.call_state().sfu().apply_upgrade_to_sfu(
        UpgradeToSfuCtx {
            local_user_id: &user_id,
            local_device_id: &device_id,
            peer_hint: &peer_hint,
            profile: viewport_profile(rt),
            expires_in_secs: MAX_CALL_JOIN_TOKEN_TTL_SECS,
            sframe_required,
            now_ms,
        },
        &msg,
    ) else {
        return;
    };
    let _ = rt
        .call_state()
        .handle_command(CallCommand::BeginUpgradeToSfu {
            call_id: msg.call_id.clone(),
            room_id: msg.room_id.clone(),
            sfu_signaling_endpoint: msg.sfu_signaling_endpoint,
            call_join_token: msg.call_join_token,
            participant_user_ids: msg.participant_user_ids,
            now_ms,
        });
    sync_ws_lifecycle(rt).await;
    let payload = json!({
        "call_id": dto.call_id,
        "room_id": dto.room_id,
        "sfu_signaling_endpoint": dto.sfu_endpoint,
        "call_join_token": dto.call_join_token,
        "expires_in_secs": dto.expires_in_secs,
        "participant_user_ids": dto.participant_user_ids,
        "can_publish": dto.can_publish,
        "can_screen_share": dto.can_screen_share,
        "sframe_required": dto.sframe_required,
    });
    publish_event(CoreEvent::SfuEventReceived {
        room_id: msg.room_id,
        event_type: "CALL_UPGRADE_TO_SFU".to_owned(),
        peer_user_id: String::new(),
        json_payload: payload.to_string(),
    });
}

pub(super) async fn handle_sfu_event(rt: &Arc<CoreRuntime>, sfu: proto::SfuEvent, now_ms: i64) {
    let stream_info = parse_producer_json(&sfu.json_payload, &sfu.peer_user_id);
    let closed_id = stream_info.as_ref().map(|info| info.producer_id.as_str());
    let outcome = rt.call_state().sfu().apply_sfu_event(
        &sfu,
        rt.current_user_id().as_deref(),
        stream_info.as_ref(),
        closed_id,
        now_ms,
    );
    let upper = sfu.event_type.trim().to_ascii_uppercase();
    if outcome.room_matched {
        if upper == "MEDIA_READY"
            && let Some(p2p_id) = outcome.p2p_call_id
        {
            let _ = rt.call_state().handle_command(CallCommand::SfuMediaReady {
                call_id: p2p_id,
                room_id: sfu.room_id.clone(),
                now_ms,
            });
            sync_ws_lifecycle(rt).await;
        } else if upper == "PEER_KICKED" && outcome.local_kicked {
            if let Some(p2p_id) = outcome.p2p_call_id {
                let _ = rt.call_state().handle_command(CallCommand::PeerKicked {
                    call_id: p2p_id,
                    room_id: sfu.room_id.clone(),
                    peer_user_id: sfu.peer_user_id.clone(),
                    now_ms,
                });
            }
            sync_ws_lifecycle(rt).await;
        } else if upper == "NEW_PRODUCER"
            && let Some(parsed) = stream_info
            && parsed.consumer_id.is_none()
        {
            let rt_bg = Arc::clone(rt);
            let room_id = sfu.room_id.clone();
            tokio::spawn(async move {
                ensure_producer_consumed(&rt_bg, &room_id, parsed).await;
            });
        }
    }
    publish_event(CoreEvent::SfuEventReceived {
        room_id: sfu.room_id,
        event_type: sfu.event_type,
        peer_user_id: sfu.peer_user_id,
        json_payload: String::from_utf8_lossy(&sfu.json_payload).into_owned(),
    });
}

pub(super) fn handle_reconnect_media(
    rt: &Arc<CoreRuntime>,
    rec: proto::ReconnectMedia,
    now_ms: i64,
) {
    if rt.call_state().sfu().is_kicked_room(&rec.room_id) {
        return;
    }
    let delay = rt.call_state().sfu().apply_reconnect_media(&rec, now_ms);
    if let Some(p2p_id) = rt.call_state().active_fsm_call_id() {
        let _ = rt.call_state().handle_command(CallCommand::ReconnectMedia {
            call_id: p2p_id,
            room_id: rec.room_id.clone(),
            jitter_ms: rec.jitter_ms,
            reason: rec.reason.clone(),
            now_ms,
        });
    }
    publish_event(CoreEvent::SfuEventReceived {
        room_id: rec.room_id.clone(),
        event_type: "RECONNECT_MEDIA".to_owned(),
        peer_user_id: String::new(),
        json_payload: json!({ "jitter_ms": rec.jitter_ms, "reason": rec.reason }).to_string(),
    });
    if let Some(delay_ms) = delay {
        let rt_bg = Arc::clone(rt);
        let room_id = rec.room_id;
        tokio::spawn(async move {
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            renegotiate_join_after_reconnect(&rt_bg, &room_id).await;
        });
    }
}

pub(super) fn try_handle_third_party_invite_terminal(
    rt: &CoreRuntime,
    call_id: &str,
    event_type: &str,
    reason: &str,
) -> bool {
    let Some((parent_id, _)) = call_id.split_once(":sfu-inv-") else {
        return false;
    };
    if !rt.call_state().sfu().has_pending_upgrade_for(parent_id) {
        return false;
    }
    rt.call_state().sfu().fail_pending_upgrade(
        parent_id,
        reason,
        CoreError::from_code(CoreErrorCode::Conflict),
    );
    publish_event(CoreEvent::SfuEventReceived {
        room_id: String::new(),
        event_type: "UPGRADE_REJECTED".to_owned(),
        peer_user_id: String::new(),
        json_payload: json!({
            "call_id": parent_id,
            "invite_call_id": call_id,
            "reason": reason,
            "source_event": event_type,
        })
        .to_string(),
    });
    true
}

async fn renegotiate_join_after_reconnect(rt: &CoreRuntime, room_id: &str) {
    if rt.call_state().sfu().is_kicked_room(room_id)
        || !rt.call_state().sfu().is_reconnecting_room(room_id)
    {
        return;
    }
    let now_ms = Utc::now().timestamp_millis();
    let device_id = rt.http().current_device_id().unwrap_or_default();
    let params = json!({ "device_id": device_id, "reconnect": true }).to_string();
    let Ok(req) = rt.call_state().sfu().build_control_request(
        room_id,
        SfuControlActionKind::Join,
        params.as_bytes(),
        now_ms,
    ) else {
        return;
    };
    let Some(ws) = rt.current_ws().await else {
        return;
    };
    if ws.is_closed() {
        return;
    }
    let (had_send, had_screen) = rt
        .call_state()
        .sfu()
        .prepare_media_state_for_reconnect(room_id);
    let Ok(resp) = ws
        .send_request(proto::WirePayload {
            body: Some(wire_payload::Body::SfuControlRequest(req)),
        })
        .await
    else {
        return;
    };
    let Some(wire_payload::Body::SfuControlResponse(ctrl)) = resp.body else {
        return;
    };
    if !rt.call_state().sfu().has_matching_room(room_id)
        || rt.call_state().sfu().is_kicked_room(room_id)
    {
        return;
    }
    consume_active_producers(rt, room_id, &ctrl.json_result).await;
    restore_send_media_after_reconnect(rt, room_id, had_send, had_screen).await;
    emit_reconnect_media_ready(rt, room_id).await;
}

async fn emit_reconnect_media_ready(rt: &CoreRuntime, room_id: &str) {
    let now_ms = Utc::now().timestamp_millis();
    let ReconnectMediaCompletion::Completed {
        p2p_call_id: maybe_p2p_id,
    } = rt
        .call_state()
        .sfu()
        .complete_reconnect_media_if_pending(room_id, now_ms)
    else {
        return;
    };
    if let Some(p2p_id) = maybe_p2p_id {
        let _ = rt.call_state().handle_command(CallCommand::SfuMediaReady {
            call_id: p2p_id,
            room_id: room_id.to_owned(),
            now_ms,
        });
        sync_ws_lifecycle(rt).await;
    }
    publish_event(CoreEvent::SfuEventReceived {
        room_id: room_id.to_owned(),
        event_type: "MEDIA_READY".to_owned(),
        peer_user_id: String::new(),
        json_payload: json!({ "room_id": room_id, "reconnect": true }).to_string(),
    });
}
