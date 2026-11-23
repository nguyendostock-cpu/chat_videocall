//! Real-UUID SFU transport/consumer synchronization (`CREATE_TRANSPORT`, `CONSUME`, `PRODUCE`)
//! and reconnect media restoration (`BLK-G3-P3-01`, `BLK-G3-P3-02`).

use std::collections::HashMap;
use std::sync::Arc;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use serde_json::json;
use tracing::debug;

use crate::sfu::{SfuControlActionKind, ViewportTrackKind};
use crate::transport::WsTransport as _;

use super::error::{CoreError, CoreErrorCode};
use super::runtime::CoreRuntime;
pub(super) use super::sfu_wire_parser::{
    ParsedProducerWire, has_valid_uuid_consumer_id, is_valid_uuid, parse_active_producers_json,
    parse_producer_json,
};
use super::sfu_wire_parser::{extract_control_result_text, extract_json_str, is_recv_direction};

#[derive(Debug, Clone)]
pub(super) struct CachedTransport {
    pub(super) transport_id: String,
    pub(super) json_result: String,
}

#[derive(Debug, Clone)]
pub(super) struct CachedConsumer {
    pub(super) json_result: String,
}

#[derive(Debug, Default)]
pub(super) struct SfuMediaTransportState {
    pub(super) recv_transport: Option<CachedTransport>,
    pub(super) send_transport: Option<CachedTransport>,
    pub(super) had_send_transport: bool,
    pub(super) local_screen_producer_id: Option<String>,
    pub(super) consumers_by_producer: HashMap<String, CachedConsumer>,
}

pub(super) async fn ensure_producer_consumed(
    rt: &Arc<CoreRuntime>,
    room_id: &str,
    producer: ParsedProducerWire,
) {
    if is_local_user(rt, &producer.peer_user_id) || !is_valid_uuid(&producer.producer_id) {
        return;
    }
    let _guard = rt.call_state().sfu().media_sync_lock.lock().await;
    consume_one_locked(rt, room_id, &producer).await;
}

pub(super) async fn consume_active_producers(rt: &CoreRuntime, room_id: &str, join_json: &[u8]) {
    let producers: Vec<ParsedProducerWire> = parse_active_producers_json(join_json)
        .into_iter()
        .filter(|p| !is_local_user(rt, &p.peer_user_id) && is_valid_uuid(&p.producer_id))
        .collect();
    if producers.is_empty() {
        return;
    }
    let _guard = rt.call_state().sfu().media_sync_lock.lock().await;
    for producer in &producers {
        consume_one_locked(rt, room_id, producer).await;
    }
}

pub(super) async fn restore_send_media_after_reconnect(
    rt: &CoreRuntime,
    room_id: &str,
    had_send: bool,
    had_screen_share: bool,
) {
    if !had_send && !had_screen_share {
        return;
    }
    let _guard = rt.call_state().sfu().media_sync_lock.lock().await;
    if !rt.call_state().sfu().has_matching_room(room_id) {
        return;
    }
    let params = json!({ "direction": "send" }).to_string();
    let Some(resp_text) =
        send_best_effort_control(rt, room_id, SfuControlActionKind::CreateTransport, &params).await
    else {
        return;
    };
    let Some(send_tid) = record_transport_response(rt, "send", &resp_text) else {
        return;
    };
    if had_screen_share {
        let produce_params = json!({
            "transport_id": send_tid,
            "kind": "video",
            "source_kind": "screen_share",
        })
        .to_string();
        if let Some(prod_resp) =
            send_best_effort_control(rt, room_id, SfuControlActionKind::Produce, &produce_params)
                .await
        {
            observe_produce_response(rt, &produce_params, &prod_resp);
        }
    }
}

pub(super) async fn send_transport_or_consume_control(
    rt: &CoreRuntime,
    room_id: &str,
    kind: SfuControlActionKind,
    json_params: &str,
) -> Result<Option<String>, CoreError> {
    if !rt.call_state().sfu().has_matching_room(room_id) {
        return Err(CoreError::from_code(CoreErrorCode::Conflict));
    }
    let _guard = rt.call_state().sfu().media_sync_lock.lock().await;
    if kind == SfuControlActionKind::CreateTransport && is_recv_direction(json_params) {
        if let Some(cached) = rt.call_state().sfu().cached_recv_transport_json() {
            return Ok(Some(cached));
        }
    } else if kind == SfuControlActionKind::Consume
        && let Some(pid) = extract_json_str(json_params, "producer_id")
        && let Some(cached) = rt.call_state().sfu().cached_consumer_json(&pid)
    {
        return Ok(Some(cached));
    }
    let resp_text = send_control_wire(rt, room_id, kind, json_params).await?;
    if kind == SfuControlActionKind::CreateTransport {
        let dir = if is_recv_direction(json_params) {
            "recv"
        } else {
            "send"
        };
        let _ = record_transport_response(rt, dir, &resp_text);
    } else if kind == SfuControlActionKind::Consume {
        record_consume_response(rt, room_id, &resp_text, None);
    }
    Ok(Some(resp_text))
}

pub(super) async fn send_control_wire(
    rt: &CoreRuntime,
    room_id: &str,
    kind: SfuControlActionKind,
    json_params: &str,
) -> Result<String, CoreError> {
    let ws = super::calls::require_active_ws(rt).await?;
    let now_ms = Utc::now().timestamp_millis();
    let req = rt.call_state().sfu().build_control_request(
        room_id,
        kind,
        json_params.as_bytes(),
        now_ms,
    )?;
    let frame = proto::WirePayload {
        body: Some(wire_payload::Body::SfuControlRequest(req)),
    };
    let resp = match ws.send_request(frame).await {
        Ok(resp) => resp,
        Err(err) => {
            if rt
                .call_state()
                .sfu()
                .on_control_error(room_id, err.code(), err.detail())
            {
                rt.call_state()
                    .fail_fsm_sfu_upgrade(room_id, err.detail(), now_ms);
            }
            return Err(CoreError::from(err));
        }
    };
    Ok(extract_control_result_text(resp))
}

pub(super) fn observe_produce_response(rt: &CoreRuntime, json_params: &str, resp_text: &str) {
    let source_kind = extract_json_str(resp_text, "source_kind")
        .or_else(|| extract_json_str(json_params, "source_kind"))
        .map(|s| s.trim().to_ascii_lowercase());
    let producer_id = extract_json_str(resp_text, "producer_id");
    if let Ok(mut ms) = rt.call_state().sfu().media_state.lock() {
        ms.had_send_transport = true;
        if matches!(
            source_kind.as_deref(),
            Some("screen_share" | "screenshare" | "screen")
        ) && let Some(pid) = producer_id
        {
            ms.local_screen_producer_id = Some(pid);
        }
    }
}

async fn consume_one_locked(rt: &CoreRuntime, room_id: &str, producer: &ParsedProducerWire) {
    if !rt.call_state().sfu().has_matching_room(room_id)
        || rt
            .call_state()
            .sfu()
            .cached_consumer_json(&producer.producer_id)
            .is_some()
    {
        return;
    }
    if let Some(cid) = producer.consumer_id.as_deref() {
        let now_ms = Utc::now().timestamp_millis();
        rt.call_state()
            .sfu()
            .upsert_consumed_stream(room_id, producer, cid, now_ms);
        return;
    }
    let Some(recv_tid) = ensure_recv_transport_locked(rt, room_id).await else {
        return;
    };
    let params = json!({
        "transport_id": recv_tid,
        "producer_id": producer.producer_id,
    })
    .to_string();
    if let Some(resp_text) =
        send_best_effort_control(rt, room_id, SfuControlActionKind::Consume, &params).await
    {
        record_consume_response(rt, room_id, &resp_text, Some(producer));
    }
}

async fn ensure_recv_transport_locked(rt: &CoreRuntime, room_id: &str) -> Option<String> {
    if let Some(tid) = rt.call_state().sfu().cached_recv_transport_id() {
        return Some(tid);
    }
    let params = json!({ "direction": "recv" }).to_string();
    let resp_text =
        send_best_effort_control(rt, room_id, SfuControlActionKind::CreateTransport, &params)
            .await?;
    record_transport_response(rt, "recv", &resp_text)
}

async fn send_best_effort_control(
    rt: &CoreRuntime,
    room_id: &str,
    kind: SfuControlActionKind,
    json_params: &str,
) -> Option<String> {
    let ws = rt.current_ws().await?;
    if ws.is_closed() {
        return None;
    }
    let now_ms = Utc::now().timestamp_millis();
    let req = rt
        .call_state()
        .sfu()
        .build_control_request(room_id, kind, json_params.as_bytes(), now_ms)
        .ok()?;
    let frame = proto::WirePayload {
        body: Some(wire_payload::Body::SfuControlRequest(req)),
    };
    match ws.send_request(frame).await {
        Ok(resp) => Some(extract_control_result_text(resp)),
        Err(err) => {
            debug!(
                target: "core_sdk::api::sfu_media_sync",
                action = kind.as_wire_str(),
                error_code = err.code().as_str(),
                "SFU media sync control failed"
            );
            None
        }
    }
}

fn record_transport_response(rt: &CoreRuntime, direction: &str, resp_text: &str) -> Option<String> {
    let tid = extract_json_str(resp_text, "transport_id").filter(|id| is_valid_uuid(id))?;
    let cached = CachedTransport {
        transport_id: tid.clone(),
        json_result: resp_text.to_owned(),
    };
    if let Ok(mut ms) = rt.call_state().sfu().media_state.lock() {
        if direction == "recv" {
            ms.recv_transport = Some(cached);
        } else {
            ms.send_transport = Some(cached);
            ms.had_send_transport = true;
        }
    }
    Some(tid)
}

fn record_consume_response(
    rt: &CoreRuntime,
    room_id: &str,
    resp_text: &str,
    fallback: Option<&ParsedProducerWire>,
) {
    let parsed = parse_producer_json(
        resp_text.as_bytes(),
        fallback.map_or("", |f| f.peer_user_id.as_str()),
    );
    let Some(mut info) = parsed else {
        return;
    };
    if info.kind == ViewportTrackKind::CameraVideo
        && let Some(fb) = fallback
        && fb.kind != ViewportTrackKind::CameraVideo
    {
        info.kind = fb.kind;
    }
    let Some(cid) = info.consumer_id.clone() else {
        return;
    };
    if let Ok(mut ms) = rt.call_state().sfu().media_state.lock() {
        ms.consumers_by_producer.insert(
            info.producer_id.clone(),
            CachedConsumer {
                json_result: resp_text.to_owned(),
            },
        );
    }
    let now_ms = Utc::now().timestamp_millis();
    rt.call_state()
        .sfu()
        .upsert_consumed_stream(room_id, &info, &cid, now_ms);
}

fn is_local_user(rt: &CoreRuntime, peer_user_id: &str) -> bool {
    !peer_user_id.trim().is_empty()
        && rt
            .current_user_id()
            .is_some_and(|u| u.trim() == peer_user_id.trim())
}
