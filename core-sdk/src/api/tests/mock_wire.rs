//! Shared loopback HTTP/WebSocket mock harness for `api` live integration unit tests.

use std::time::Duration;

use chrono::Utc;
use futures_util::{SinkExt as _, StreamExt as _};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::broadcast::{Receiver, error::RecvError};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::transport::ws_client::{decode_envelope_async, encode_envelope_async};

use super::super::dto::{ClientPlatform, ConnectionStateDto, CoreEvent, CoreInitConfig};

pub(in super::super) fn make_live_cfg(
    dir: &TempDir,
    platform: ClientPlatform,
    http_url: &str,
    ws_url: &str,
    app_version: &str,
    device_name: &str,
) -> CoreInitConfig {
    CoreInitConfig {
        db_dir_path: dir.path().join("db").to_string_lossy().into_owned(),
        media_cache_dir_path: dir.path().join("media").to_string_lossy().into_owned(),
        server_base_url: http_url.to_owned(),
        ws_url: ws_url.to_owned(),
        platform,
        app_version: app_version.to_owned(),
        device_name: device_name.to_owned(),
        mobile_db_key_hex: None,
    }
}

pub(in super::super) async fn read_http_req(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0_u8; 512];
    loop {
        let n = sock.read(&mut tmp).await.expect("read");
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let hdr = String::from_utf8_lossy(&buf[..pos]);
            let len = hdr
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            if buf.len() >= pos + 4 + len {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

pub(in super::super) async fn write_http_json(
    sock: &mut tokio::net::TcpStream,
    status: &str,
    body: &str,
) {
    let raw = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    sock.write_all(raw.as_bytes()).await.expect("write");
}

pub(in super::super) async fn send_ws_body<S>(ws: &mut S, corr_id: u64, body: wire_payload::Body)
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let bytes = encode_envelope_async(
        corr_id,
        Utc::now().timestamp_millis(),
        proto::WirePayload { body: Some(body) },
        false,
    )
    .await
    .expect("encode");
    ws.send(WsMessage::Binary(bytes)).await.expect("send ws");
}

pub(in super::super) async fn recv_ws_binary<S>(ws: &mut S) -> bytes::Bytes
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    loop {
        let frame = ws.next().await.expect("ws frame").expect("ws ok");
        if let WsMessage::Binary(bin) = frame {
            return bin;
        }
    }
}

pub(in super::super) async fn recv_ws_envelope<S>(ws: &mut S) -> (u64, wire_payload::Body)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    loop {
        let bin = recv_ws_binary(ws).await;
        let dec = decode_envelope_async(bin).await.expect("decode");
        match dec.payload.body.expect("body") {
            wire_payload::Body::SyncWatermarksRequest(_) => {
                send_ws_body(
                    ws,
                    dec.correlation_id,
                    wire_payload::Body::SyncWatermarksResponse(
                        proto::SyncWatermarksResponse::default(),
                    ),
                )
                .await;
            }
            other => return (dec.correlation_id, other),
        }
    }
}

pub(in super::super) async fn accept_ws_hello<S>(ws: &mut S, expected_token: Option<&str>)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let hello = decode_envelope_async(recv_ws_binary(ws).await)
        .await
        .expect("decode hello");
    if let Some(tok) = expected_token {
        assert!(matches!(
            hello.payload.body,
            Some(wire_payload::Body::ClientHello(ref ch)) if ch.access_token == tok
        ));
    }
    send_ws_body(
        ws,
        hello.correlation_id,
        wire_payload::Body::ServerHello(proto::ServerHello {
            negotiated_version: 1,
            server_time_ms: Utc::now().timestamp_millis(),
            heartbeat_interval_secs: 45,
            max_text_bytes: 16_384,
            max_ws_frame_bytes: 262_144,
            server_ttl_days: 14,
        }),
    )
    .await;
}

pub(in super::super) async fn accept_ws_hello_and_sync<S>(ws: &mut S, expected_token: &str)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    accept_ws_hello(ws, Some(expected_token)).await;
    let sync_req = decode_envelope_async(recv_ws_binary(ws).await)
        .await
        .expect("decode sync");
    assert!(matches!(
        sync_req.payload.body,
        Some(wire_payload::Body::SyncWatermarksRequest(_))
    ));
    send_ws_body(
        ws,
        sync_req.correlation_id,
        wire_payload::Body::SyncWatermarksResponse(proto::SyncWatermarksResponse::default()),
    )
    .await;
}

pub(in super::super) async fn wait_for_event<F>(
    rx: &mut Receiver<CoreEvent>,
    mut pred: F,
) -> CoreEvent
where
    F: FnMut(&CoreEvent) -> bool,
{
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match rx.recv().await {
                Ok(ev) if pred(&ev) => return ev,
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => {
                    return CoreEvent::ConnectionStateChanged {
                        state: ConnectionStateDto::Offline,
                    };
                }
            }
        }
    })
    .await
    .expect("timed out waiting for CoreEvent")
}

pub(in super::super) async fn wait_for_conn_state(
    rx: &mut Receiver<CoreEvent>,
    target: ConnectionStateDto,
) {
    let _ = wait_for_event(
        rx,
        |e| matches!(e, CoreEvent::ConnectionStateChanged { state } if *state == target),
    )
    .await;
}
