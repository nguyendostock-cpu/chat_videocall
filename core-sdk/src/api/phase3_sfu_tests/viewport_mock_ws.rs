//! Mock WebSocket SFU server for [`super::viewport_and_reconnect`] verifying real-UUID `CONSUME`,
//! `source_kind: "screen_share"`, `call_join_token` in `JOIN` `json_params`, and `RECONNECT_MEDIA`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use super::super::tests::mock_wire::{accept_ws_hello, recv_ws_envelope, send_ws_body};

pub(super) const RECV_TID: &str = "01950000-0000-7000-8000-000000000010";
pub(super) const AUD_PID: &str = "01950000-0000-7000-8000-000000000101";
pub(super) const VID1_PID: &str = "01950000-0000-7000-8000-000000000102";
pub(super) const VID2_PID: &str = "01950000-0000-7000-8000-000000000103";
pub(super) const SCR_PID: &str = "01950000-0000-7000-8000-000000000104";
pub(super) const AUD_CID: &str = "01950000-0000-7000-8000-000000000201";
pub(super) const VID1_CID: &str = "01950000-0000-7000-8000-000000000202";
pub(super) const VID2_CID: &str = "01950000-0000-7000-8000-000000000203";
pub(super) const SCR_CID: &str = "01950000-0000-7000-8000-000000000204";

#[derive(Default)]
pub(super) struct VpTestCounters {
    pub(super) pause_count: AtomicUsize,
    pub(super) consume_count: AtomicUsize,
    pub(super) recv_transport_count: AtomicUsize,
    pub(super) reconnect_count: AtomicUsize,
    pub(super) screen_high_layer_seen: AtomicBool,
}

#[derive(Default)]
struct VpServerProgress {
    sent_new_producers: bool,
    sent_reconnect: bool,
    sent_kick: bool,
}

pub(super) async fn run_vp_ws_server(ws_listener: TcpListener, counters: Arc<VpTestCounters>) {
    let (tcp, _) = ws_listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("ws");
    accept_ws_hello(&mut ws, None).await;
    emit_vp_initial_join(&mut ws).await;

    let mut progress = VpServerProgress::default();
    while let Ok((corr, body)) =
        tokio::time::timeout(Duration::from_secs(3), recv_ws_envelope(&mut ws)).await
    {
        let wire_payload::Body::SfuControlRequest(req) = body else {
            continue;
        };
        handle_vp_ws_ctrl(&mut ws, corr, req, &counters, &mut progress).await;
        if progress.sent_kick {
            break;
        }
    }
}

async fn emit_vp_initial_join<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let (join_corr, join_body) = recv_ws_envelope(ws).await;
    let join_req = match join_body {
        wire_payload::Body::SfuControlRequest(r) => Some(r),
        _ => None,
    }
    .expect("initial JOIN");
    let join_params: Value = serde_json::from_slice(&join_req.json_params).expect("join params");
    assert_eq!(
        join_params.get("call_join_token").and_then(Value::as_str),
        Some("vp-jwt")
    );
    let join_result = json!({
        "room_id": "sfu-conv-vp",
        "active_producers": [
            { "producer_id": AUD_PID, "user_id": "u-peer", "kind": "audio", "source_kind": "microphone" },
            { "producer_id": SCR_PID, "user_id": "u-peer", "kind": "video", "source_kind": "screen_share" }
        ]
    });
    send_ws_body(
        ws,
        join_corr,
        wire_payload::Body::SfuControlResponse(proto::SfuControlResponse {
            room_id: "sfu-conv-vp".to_owned(),
            action: "JOIN".to_owned(),
            json_result: join_result.to_string().into_bytes(),
        }),
    )
    .await;
    send_ws_body(
        ws,
        0,
        wire_payload::Body::SfuEvent(proto::SfuEvent {
            room_id: "sfu-conv-vp".to_owned(),
            event_type: "MEDIA_READY".to_owned(),
            peer_user_id: String::new(),
            json_payload: Vec::new(),
        }),
    )
    .await;
}

async fn send_sfu_ctrl_json<S>(ws: &mut S, corr: u64, req: &proto::SfuControlRequest, body: Value)
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    send_ws_body(
        ws,
        corr,
        wire_payload::Body::SfuControlResponse(proto::SfuControlResponse {
            room_id: req.room_id.clone(),
            action: req.action.clone(),
            json_result: body.to_string().into_bytes(),
        }),
    )
    .await;
}

async fn handle_vp_ws_ctrl<S>(
    ws: &mut S,
    corr: u64,
    req: proto::SfuControlRequest,
    counters: &VpTestCounters,
    progress: &mut VpServerProgress,
) where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let params: Value = serde_json::from_slice(&req.json_params).unwrap_or(Value::Null);
    match req.action.as_str() {
        "CREATE_TRANSPORT" => {
            counters.recv_transport_count.fetch_add(1, Ordering::SeqCst);
            send_sfu_ctrl_json(ws, corr, &req, json!({ "transport_id": RECV_TID })).await;
        }
        "CONSUME" => handle_vp_consume(ws, corr, &req, &params, counters, progress).await,
        "PAUSE_CONSUMER" | "RESUME_CONSUMER" | "SET_LAYERS" => {
            handle_vp_consumer_ctrl(ws, corr, &req, &params, counters, progress).await;
        }
        "JOIN" if params.get("reconnect") == Some(&Value::Bool(true)) => {
            handle_vp_reconnect_join(ws, corr, &req, &params, counters).await;
        }
        _ => send_sfu_ctrl_json(ws, corr, &req, json!({})).await,
    }
}

async fn handle_vp_consume<S>(
    ws: &mut S,
    corr: u64,
    req: &proto::SfuControlRequest,
    params: &Value,
    counters: &VpTestCounters,
    progress: &mut VpServerProgress,
) where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let pid = params
        .get("producer_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(Uuid::parse_str(pid).is_ok(), "non-UUID producer_id: {pid}");
    let (cid, kind, src) = map_producer_to_consumer(pid);
    counters.consume_count.fetch_add(1, Ordering::SeqCst);
    let body = json!({
        "consumer_id": cid,
        "producer_id": pid,
        "producer_user_id": "u-peer",
        "kind": kind,
        "source_kind": src
    });
    send_sfu_ctrl_json(ws, corr, req, body).await;
    if !progress.sent_new_producers && pid == SCR_PID {
        progress.sent_new_producers = true;
        emit_camera_new_producers(ws).await;
    } else if progress.sent_reconnect && counters.reconnect_count.load(Ordering::SeqCst) >= 1 {
        progress.sent_kick = true;
        tokio::time::sleep(Duration::from_millis(40)).await;
        send_ws_body(
            ws,
            0,
            wire_payload::Body::SfuEvent(proto::SfuEvent {
                room_id: "sfu-conv-vp".to_owned(),
                event_type: "PEER_KICKED".to_owned(),
                peer_user_id: "u-sfu-3".to_owned(),
                json_payload: Vec::new(),
            }),
        )
        .await;
    }
}

async fn handle_vp_consumer_ctrl<S>(
    ws: &mut S,
    corr: u64,
    req: &proto::SfuControlRequest,
    params: &Value,
    counters: &VpTestCounters,
    progress: &mut VpServerProgress,
) where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let cid = params
        .get("consumer_id")
        .and_then(Value::as_str)
        .expect("consumer_id required");
    assert!(Uuid::parse_str(cid).is_ok(), "non-UUID consumer_id: {cid}");
    if req.action == "PAUSE_CONSUMER" {
        assert_ne!(cid, AUD_CID);
        counters.pause_count.fetch_add(1, Ordering::SeqCst);
    } else if req.action == "SET_LAYERS"
        && cid == SCR_CID
        && params.get("spatial").and_then(Value::as_u64) == Some(2)
    {
        counters
            .screen_high_layer_seen
            .store(true, Ordering::SeqCst);
    }
    send_sfu_ctrl_json(ws, corr, req, json!({})).await;
    if req.action == "RESUME_CONSUMER" && !progress.sent_reconnect {
        progress.sent_reconnect = true;
        send_ws_body(
            ws,
            0,
            wire_payload::Body::ReconnectMedia(proto::ReconnectMedia {
                room_id: "sfu-conv-vp".to_owned(),
                jitter_ms: 40,
                reason: "SFU_WORKER_RESTART".to_owned(),
            }),
        )
        .await;
    }
}

async fn handle_vp_reconnect_join<S>(
    ws: &mut S,
    corr: u64,
    req: &proto::SfuControlRequest,
    params: &Value,
    counters: &VpTestCounters,
) where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    assert_eq!(
        params.get("call_join_token").and_then(Value::as_str),
        Some("vp-jwt")
    );
    assert_eq!(
        params.get("device_id").and_then(Value::as_str),
        Some("dev-sfu-1")
    );
    counters.reconnect_count.fetch_add(1, Ordering::SeqCst);
    send_sfu_ctrl_json(
        ws,
        corr,
        req,
        json!({
            "room_id": "sfu-conv-vp",
            "active_producers": [
                { "producer_id": SCR_PID, "user_id": "u-peer", "kind": "video", "source_kind": "screen_share" }
            ]
        }),
    )
    .await;
}

async fn emit_camera_new_producers<S>(ws: &mut S)
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    for pid in [VID1_PID, VID2_PID] {
        let payload = json!({
            "producer_id": pid,
            "user_id": "u-peer",
            "kind": "video",
            "source_kind": "camera"
        });
        send_ws_body(
            ws,
            0,
            wire_payload::Body::SfuEvent(proto::SfuEvent {
                room_id: "sfu-conv-vp".to_owned(),
                event_type: "NEW_PRODUCER".to_owned(),
                peer_user_id: "u-peer".to_owned(),
                json_payload: payload.to_string().into_bytes(),
            }),
        )
        .await;
    }
}

fn map_producer_to_consumer(pid: &str) -> (&'static str, &'static str, &'static str) {
    match pid {
        AUD_PID => (AUD_CID, "audio", "microphone"),
        VID2_PID => (VID2_CID, "video", "camera"),
        SCR_PID => (SCR_CID, "video", "screen_share"),
        _ => (VID1_CID, "video", "camera"),
    }
}
