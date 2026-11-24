//! Outbound Phase 3 SFU async orchestration (`issue_sfu_token`, `CallInviteThirdParty`,
//! `SfuControlRequest`, `250 ms` Viewport debounce, and app minimize lifecycle pause).

use std::sync::Arc;
use std::time::Duration;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use tokio::time::timeout;
use tracing::debug;

use crate::call_fsm::{CallEndReason, CallState};
use crate::secrets::SecretString;
use crate::sfu::{
    DEFAULT_VIEWPORT_DEBOUNCE_MS, DirectSfuJoinInput, MAX_SFU_PARTICIPANTS,
    P2P_UPGRADE_INVITE_TIMEOUT_MS, SfuControlActionKind, SfuViewportProfile,
};
use crate::transport::WsTransport as _;
use crate::transport::http_client::IssueSfuTokenRequest;

use super::calls::require_active_ws;
use super::dto::AppLifecyclePhase;
use super::dto_calls::SfuJoinInfoDto;
use super::error::{CoreError, CoreErrorCode};
use super::phase4_e2ee_ops::hydrate_conv_e2ee_meta;
use super::phase4_telemetry::hydrate_preferred_region_meta;
use super::runtime::{CoreRuntime, get_runtime};
pub(super) use super::sfu_event_handlers::{
    handle_call_upgrade_to_sfu, handle_reconnect_media, handle_sfu_event,
    try_handle_third_party_invite_terminal,
};
use super::sfu_media_sync::{
    consume_active_producers, has_valid_uuid_consumer_id, observe_produce_response,
    send_control_wire, send_transport_or_consume_control,
};
use super::sfu_wire_parser::{
    WIRE_ACTION_CLOSE_PRODUCER, extract_control_result_text, parse_close_producer_id,
    parse_sfu_control_action,
};
use super::ws_connector::sync_ws_lifecycle;

#[must_use]
pub(super) fn viewport_profile(rt: &CoreRuntime) -> SfuViewportProfile {
    if rt.config().platform.is_mobile() {
        SfuViewportProfile::Mobile
    } else {
        SfuViewportProfile::Desktop
    }
}

pub(super) async fn join_group_sfu(
    conversation_id: String,
    _video_enabled: bool,
) -> Result<SfuJoinInfoDto, CoreError> {
    if conversation_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    rt.call_state()
        .sfu()
        .ensure_can_join_conversation(&conversation_id)?;
    let _ws = require_active_ws(&rt).await?;
    let resp = issue_regional_sfu_token(&rt, &conversation_id).await?;
    let participants = resolve_group_participants(&rt, &conversation_id).await?;
    let can_publish = resp.can_publish.unwrap_or(true);
    let can_screen_share = resp.can_screen_share.unwrap_or(true);
    let sframe_required =
        resp.sframe_required || rt.phase4().get_conv_e2ee(&conversation_id).sframe_enabled;
    let now_ms = Utc::now().timestamp_millis();
    rt.call_state().sfu().join_group_room(
        &rt.current_user_id().unwrap_or_default(),
        &rt.http().current_device_id().unwrap_or_default(),
        DirectSfuJoinInput {
            room_id: resp.room_id.clone(),
            signaling_endpoint: resp.sfu_endpoint.clone(),
            call_join_token: SecretString::new(resp.call_join_token.clone()),
            expires_in_secs: resp.expires_in_secs,
            can_publish,
            can_screen_share,
            participant_user_ids: participants.clone(),
        },
        viewport_profile(&rt),
        now_ms,
    )?;
    sync_ws_lifecycle(&rt).await;
    Ok(SfuJoinInfoDto {
        call_id: resp.room_id.clone(),
        room_id: resp.room_id,
        sfu_endpoint: resp.sfu_endpoint,
        call_join_token: resp.call_join_token,
        expires_in_secs: resp.expires_in_secs,
        participant_user_ids: participants,
        can_publish,
        can_screen_share,
        sframe_required,
    })
}

async fn issue_regional_sfu_token(
    rt: &CoreRuntime,
    conversation_id: &str,
) -> Result<crate::transport::IssueSfuTokenResponse, CoreError> {
    hydrate_preferred_region_meta(rt).await;
    hydrate_conv_e2ee_meta(rt, conversation_id).await;
    let preferred_region = rt.phase4().preferred_region();
    let resp = rt
        .http()
        .issue_sfu_token_for_region(
            conversation_id,
            &IssueSfuTokenRequest {
                conversation_id: Some(conversation_id.to_owned()),
                room_id: None,
                invite_user_ids: Vec::new(),
            },
            preferred_region.as_deref(),
        )
        .await?;
    if let Some(ref active_region) = resp.region {
        rt.phase4()
            .record_active_media_region(active_region.clone(), resp.failover_applied);
    }
    Ok(resp)
}

pub(super) async fn upgrade_to_sfu(
    call_id: String,
    invite_user_ids: Vec<String>,
) -> Result<SfuJoinInfoDto, CoreError> {
    let cleaned = dedupe_ids(invite_user_ids);
    if call_id.trim().is_empty() || cleaned.is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let ws = require_active_ws(&rt).await?;
    let (peer_user_id, fsm_state) = rt.call_state().active_p2p_peer(&call_id)?;
    if fsm_state != CallState::Active {
        return Err(CoreError::from_code(CoreErrorCode::Conflict));
    }
    let now_ms = Utc::now().timestamp_millis();
    let (wire_payload, rx) = rt.call_state().sfu().prepare_p2p_upgrade_invite(
        &call_id,
        &rt.current_user_id().unwrap_or_default(),
        &rt.http().current_device_id().unwrap_or_default(),
        &peer_user_id,
        cleaned,
        now_ms,
    )?;
    if let Err(err) = ws.send_fire_and_forget(wire_payload).await {
        let mapped = CoreError::from(err);
        rt.call_state()
            .sfu()
            .fail_pending_upgrade(&call_id, "ws_send_failed", mapped.clone());
        return Err(mapped);
    }

    let wait_budget = Duration::from_millis(P2P_UPGRADE_INVITE_TIMEOUT_MS.saturating_add(1_000));
    if let Ok(Ok(res)) = timeout(wait_budget, rx).await {
        res
    } else {
        let err = CoreError::from_code(CoreErrorCode::Conflict);
        rt.call_state()
            .sfu()
            .fail_pending_upgrade(&call_id, "upgrade_timeout", err.clone());
        Err(err)
    }
}

pub(super) async fn send_control(
    room_id: String,
    action: String,
    json_params: String,
) -> Result<String, CoreError> {
    if room_id.trim().is_empty() || action.trim().is_empty() || json_params.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    if parse_sfu_control_action(&action) == Some(proto::SfuControlAction::CloseProducer) {
        return send_close_producer_control(&room_id, &json_params).await;
    }
    let kind = SfuControlActionKind::from_wire_str(&action)
        .ok_or_else(|| CoreError::invalid_input("error.common.invalid_input"))?;
    let rt = get_runtime()?;
    if rt.call_state().sfu().is_kicked_room(&room_id) {
        return Err(CoreError::from_code(CoreErrorCode::Forbidden));
    }
    if matches!(
        kind,
        SfuControlActionKind::PauseConsumer
            | SfuControlActionKind::ResumeConsumer
            | SfuControlActionKind::SetLayers
    ) && !has_valid_uuid_consumer_id(&json_params)
    {
        if !rt.call_state().sfu().has_matching_room(&room_id) {
            return Err(CoreError::from_code(CoreErrorCode::Conflict));
        }
        return Ok(r#"{"skipped":true}"#.to_owned());
    }
    if matches!(
        kind,
        SfuControlActionKind::CreateTransport | SfuControlActionKind::Consume
    ) && let Some(result) =
        send_transport_or_consume_control(&rt, &room_id, kind, &json_params).await?
    {
        return Ok(result);
    }
    let text = send_control_wire(&rt, &room_id, kind, &json_params).await?;
    let now_ms = Utc::now().timestamp_millis();
    match kind {
        SfuControlActionKind::Join => {
            consume_active_producers(&rt, &room_id, text.as_bytes()).await;
        }
        SfuControlActionKind::Produce => {
            observe_produce_response(&rt, &json_params, &text);
        }
        SfuControlActionKind::Leave => {
            let _ = rt.call_state().sfu().leave_room(&room_id);
            rt.call_state()
                .end_fsm_sfu_if_active(&room_id, CallEndReason::Normal, now_ms);
            sync_ws_lifecycle(&rt).await;
        }
        _ => {}
    }
    Ok(text)
}

pub(super) async fn close_producer(room_id: String, producer_id: String) -> Result<(), CoreError> {
    let trimmed_room = room_id.trim();
    let trimmed_pid = producer_id.trim();
    if trimmed_room.is_empty() || trimmed_pid.is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let params = serde_json::json!({ "producer_id": trimmed_pid }).to_string();
    let _ = send_close_producer_control(trimmed_room, &params).await?;
    Ok(())
}

async fn send_close_producer_control(
    room_id: &str,
    json_params: &str,
) -> Result<String, CoreError> {
    let producer_id = parse_close_producer_id(json_params)
        .ok_or_else(|| CoreError::invalid_input("error.common.invalid_input"))?;
    let rt = get_runtime()?;
    if rt.call_state().sfu().is_kicked_room(room_id) {
        return Err(CoreError::from_code(CoreErrorCode::Forbidden));
    }
    if !rt.call_state().sfu().has_matching_room(room_id) {
        return Err(CoreError::from_code(CoreErrorCode::Conflict));
    }
    let ws = require_active_ws(&rt).await?;
    let canonical_params = serde_json::json!({ "producer_id": producer_id }).to_string();
    let req = proto::SfuControlRequest {
        room_id: room_id.to_owned(),
        action: WIRE_ACTION_CLOSE_PRODUCER.to_owned(),
        call_join_token: String::new(),
        json_params: canonical_params.into_bytes(),
    };
    let resp = ws
        .send_request(proto::WirePayload {
            body: Some(wire_payload::Body::SfuControlRequest(req)),
        })
        .await?;
    if let Ok(mut ms) = rt.call_state().sfu().media_state.lock()
        && ms.local_screen_producer_id.as_deref() == Some(producer_id.as_str())
    {
        ms.local_screen_producer_id = None;
    }
    Ok(extract_control_result_text(resp))
}

pub(super) async fn leave_group_sfu(room_id: String) -> Result<(), CoreError> {
    if room_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let ws = require_active_ws(&rt).await?;
    let now_ms = Utc::now().timestamp_millis();
    let maybe_req = rt.call_state().sfu().leave_room(&room_id)?;
    rt.call_state()
        .end_fsm_sfu_if_active(&room_id, CallEndReason::Normal, now_ms);
    if let Some(req) = maybe_req {
        let _ = ws
            .send_request(proto::WirePayload {
                body: Some(wire_payload::Body::SfuControlRequest(req)),
            })
            .await;
    }
    sync_ws_lifecycle(&rt).await;
    Ok(())
}

pub(super) async fn update_viewport(
    room_id: String,
    visible_producer_ids: Vec<String>,
    is_app_minimized: bool,
) -> Result<(), CoreError> {
    if room_id.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    if rt.call_state().sfu().is_kicked_room(&room_id) {
        return Err(CoreError::from_code(CoreErrorCode::Forbidden));
    }
    let _ws = require_active_ws(&rt).await?;
    let now_ms = Utc::now().timestamp_millis();
    let viewport_gen = rt.call_state().sfu().queue_viewport_update(
        &room_id,
        visible_producer_ids,
        is_app_minimized,
        viewport_profile(&rt),
        now_ms,
    )?;
    let rt_bg = Arc::clone(&rt);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(DEFAULT_VIEWPORT_DEBOUNCE_MS)).await;
        let reqs = rt_bg
            .call_state()
            .sfu()
            .flush_viewport_if_generation(&room_id, viewport_gen);
        send_viewport_controls(&rt_bg, reqs).await;
    });
    Ok(())
}

pub(super) async fn sync_sfu_lifecycle(rt: &Arc<CoreRuntime>, state: AppLifecyclePhase) {
    let minimized = !matches!(state, AppLifecyclePhase::Foreground);
    let now_ms = Utc::now().timestamp_millis();
    if let Some(reqs) = rt
        .call_state()
        .sfu()
        .set_app_minimized_immediate(minimized, now_ms)
    {
        send_viewport_controls(rt, reqs).await;
    }
}

async fn resolve_group_participants(
    rt: &CoreRuntime,
    conversation_id: &str,
) -> Result<Vec<String>, CoreError> {
    let rows = rt
        .storage()
        .reader()
        .get_conversation_members(conversation_id)
        .await
        .unwrap_or_default();
    let mut ids: Vec<String> = rows.into_iter().map(|r| r.user_id).collect();
    if let Some(local_uid) = rt.current_user_id()
        && !local_uid.trim().is_empty()
    {
        ids.push(local_uid);
    }
    let cleaned = dedupe_ids(ids);
    if cleaned.len() > MAX_SFU_PARTICIPANTS {
        return Err(CoreError::from_code(CoreErrorCode::RoomCapacityReached));
    }
    Ok(cleaned)
}

fn dedupe_ids(items: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(items.len());
    for raw in items {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing: &String| existing == trimmed) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

async fn send_viewport_controls(rt: &CoreRuntime, reqs: Vec<proto::SfuControlRequest>) {
    if reqs.is_empty() {
        return;
    }
    let Some(ws) = rt.current_ws().await else {
        return;
    };
    if ws.is_closed() {
        return;
    }
    for req in reqs {
        let frame = proto::WirePayload {
            body: Some(wire_payload::Body::SfuControlRequest(req)),
        };
        if let Err(err) = ws.send_request(frame).await {
            debug!(
                target: "core_sdk::api::sfu_bridge",
                error_code = err.code().as_str(),
                "viewport SFU control frame aborted"
            );
        }
    }
}
