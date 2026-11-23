//! Loopback HTTP/WebSocket proxy servers and frame counters for `mobile_battery_proxy_test`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::Utc;
use futures_util::{SinkExt as _, StreamExt as _};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::sync::{Notify, watch};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use core_sdk::transport::{decode_envelope_async, encode_envelope_async};

#[derive(Default)]
pub(crate) struct ProxyCounters {
    pub(crate) http_requests: AtomicUsize,
    pub(crate) ws_connections: AtomicUsize,
    pub(crate) ws_frames_received: AtomicUsize,
    pub(crate) ws_pings_received: AtomicUsize,
    pub(crate) ws_closes_received: AtomicUsize,
}

impl ProxyCounters {
    pub(crate) fn snapshot(&self) -> (usize, usize, usize, usize, usize) {
        (
            self.http_requests.load(Ordering::SeqCst),
            self.ws_connections.load(Ordering::SeqCst),
            self.ws_frames_received.load(Ordering::SeqCst),
            self.ws_pings_received.load(Ordering::SeqCst),
            self.ws_closes_received.load(Ordering::SeqCst),
        )
    }
}

pub(crate) async fn spawn_http_proxy(
    listener: TcpListener,
    counters: Arc<ProxyCounters>,
    mut stop_rx: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            _ = stop_rx.changed() => {
                if *stop_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let Ok((mut sock, _)) = accepted else {
                    break;
                };
                counters.http_requests.fetch_add(1, Ordering::SeqCst);
                let req = read_http_request(&mut sock).await;
                if req.starts_with("POST /api/v1/auth/login ") {
                    let body = r#"{
                        "user": {"id":"u-bat-1","username":"alice","display_name":"Alice","email":"a@b.c","avatar_media_id":null},
                        "device_id":"dev-android-bat-1",
                        "access_token":"jwt-bat-token-1",
                        "access_expires_in_secs":900,
                        "refresh_token":"rt-bat-token-1"
                    }"#;
                    write_http_json(&mut sock, "200 OK", body).await;
                } else {
                    write_http_json(
                        &mut sock,
                        "404 Not Found",
                        r#"{"error_code":"NOT_FOUND","message":"not found"}"#,
                    )
                    .await;
                }
            }
        }
    }
}

pub(crate) async fn run_bg_and_fg_ws_proxy(
    listener: TcpListener,
    counters: Arc<ProxyCounters>,
    conn1_ready: Arc<Notify>,
    conn1_closed: Arc<Notify>,
    conn2_ready: Arc<Notify>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let (tcp1, _) = listener.accept().await.expect("accept ws 1");
    let mut ws1 = tokio_tungstenite::accept_async(tcp1).await.expect("ws1");
    counters.ws_connections.fetch_add(1, Ordering::SeqCst);
    complete_ws_handshake_and_sync(&mut ws1, &counters).await;
    conn1_ready.notify_one();
    drain_ws_until_close(&mut ws1, &counters, &conn1_closed).await;

    let (tcp2, _) = listener.accept().await.expect("accept ws 2");
    let mut ws2 = tokio_tungstenite::accept_async(tcp2).await.expect("ws2");
    counters.ws_connections.fetch_add(1, Ordering::SeqCst);
    complete_ws_handshake_and_sync(&mut ws2, &counters).await;
    conn2_ready.notify_one();
    let _ = stop_rx.changed().await;
}

pub(crate) async fn run_early_nat_cut_and_call_guard_ws_server(
    listener: TcpListener,
    counters: Arc<ProxyCounters>,
) {
    // Session 1: active-call background guard then clean shutdown once call ends.
    let (tcp1, _) = listener.accept().await.expect("accept 1");
    let mut ws1 = tokio_tungstenite::accept_async(tcp1).await.expect("ws1");
    counters.ws_connections.fetch_add(1, Ordering::SeqCst);
    complete_ws_handshake(&mut ws1, &counters).await;
    let closed1 = Notify::new();
    drain_ws_until_close(&mut ws1, &counters, &closed1).await;

    // Session 2: blackhole Pings to trigger early NAT cut adaptive step-down.
    let (tcp2, _) = listener.accept().await.expect("accept 2");
    let mut ws2 = tokio_tungstenite::accept_async(tcp2).await.expect("ws2");
    counters.ws_connections.fetch_add(1, Ordering::SeqCst);
    complete_ws_handshake(&mut ws2, &counters).await;
    let _held_ws2 = ws2;

    // Session 3: reconnect with stepped-down cadence and observe faster keepalive Ping.
    let (tcp3, _) = listener.accept().await.expect("accept 3");
    let mut ws3 = tokio_tungstenite::accept_async(tcp3).await.expect("ws3");
    counters.ws_connections.fetch_add(1, Ordering::SeqCst);
    complete_ws_handshake(&mut ws3, &counters).await;
    while let Some(Ok(frame)) = ws3.next().await {
        match frame {
            WsMessage::Ping(d) => {
                counters.ws_pings_received.fetch_add(1, Ordering::SeqCst);
                let _ = ws3.send(WsMessage::Pong(d)).await;
                break;
            }
            WsMessage::Close(_) => break,
            _ => {}
        }
    }
}

async fn read_http_request(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0_u8; 512];
    loop {
        let n = sock.read(&mut tmp).await.expect("read http");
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

async fn write_http_json(sock: &mut tokio::net::TcpStream, status: &str, body: &str) {
    let raw = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    sock.write_all(raw.as_bytes()).await.expect("write http");
}

async fn send_ws_body<S>(ws: &mut S, corr_id: u64, body: wire_payload::Body)
where
    S: futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let wire = encode_envelope_async(
        corr_id,
        Utc::now().timestamp_millis(),
        proto::WirePayload { body: Some(body) },
        false,
    )
    .await
    .expect("encode ws");
    ws.send(WsMessage::Binary(wire)).await.expect("send ws");
}

async fn recv_binary_frame<S>(ws: &mut S) -> bytes::Bytes
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let frame = ws.next().await.expect("ws frame").expect("ws ok");
    let maybe_bin = match frame {
        WsMessage::Binary(b) => Some(b),
        _ => None,
    };
    maybe_bin.expect("expected binary WebSocket frame")
}

async fn complete_ws_handshake<S>(ws: &mut S, counters: &ProxyCounters)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let hello_raw = recv_binary_frame(ws).await;
    counters.ws_frames_received.fetch_add(1, Ordering::SeqCst);
    let hello = decode_envelope_async(hello_raw)
        .await
        .expect("decode hello");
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

async fn complete_ws_handshake_and_sync<S>(ws: &mut S, counters: &ProxyCounters)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    complete_ws_handshake(ws, counters).await;
    let sync_raw = recv_binary_frame(ws).await;
    counters.ws_frames_received.fetch_add(1, Ordering::SeqCst);
    let sync_dec = decode_envelope_async(sync_raw).await.expect("decode sync");
    send_ws_body(
        ws,
        sync_dec.correlation_id,
        wire_payload::Body::SyncWatermarksResponse(proto::SyncWatermarksResponse::default()),
    )
    .await;
}

async fn drain_ws_until_close<S>(ws: &mut S, counters: &ProxyCounters, on_close: &Notify)
where
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>
        + futures_util::Sink<WsMessage, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    while let Some(Ok(frame)) = ws.next().await {
        counters.ws_frames_received.fetch_add(1, Ordering::SeqCst);
        match frame {
            WsMessage::Ping(d) => {
                counters.ws_pings_received.fetch_add(1, Ordering::SeqCst);
                let _ = ws.send(WsMessage::Pong(d)).await;
            }
            WsMessage::Close(_) => {
                counters.ws_closes_received.fetch_add(1, Ordering::SeqCst);
                on_close.notify_one();
                break;
            }
            _ => {}
        }
    }
}
