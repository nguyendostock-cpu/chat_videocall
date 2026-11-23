//! Shared in-memory Binary WebSocket test client driving `serve_websocket_session` (`WP-19a`).

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::mpsc;
use uuid::Uuid;

use chat_gateway::ws::{
    CURRENT_PROTOCOL_VERSION, WsFrameTransport, WsSessionDeps, WsStreamFrame, codec,
    serve_websocket_session,
};
use chat_proto::v1::{self as proto, wire_payload::Body};

struct ChannelWsTransport(mpsc::Receiver<WsStreamFrame>, mpsc::Sender<WsStreamFrame>);

#[async_trait]
impl WsFrameTransport for ChannelWsTransport {
    async fn recv_frame(&mut self) -> Option<Result<WsStreamFrame, String>> {
        self.0.recv().await.map(Ok)
    }

    async fn send_frame(&mut self, frame: WsStreamFrame) -> Result<(), String> {
        self.1.send(frame).await.map_err(|err| err.to_string())
    }
}

/// Authenticated Binary WebSocket client connected to a live [`WsSessionDeps`] hub.
pub(crate) struct WsConn {
    tx: mpsc::Sender<WsStreamFrame>,
    rx: mpsc::Receiver<WsStreamFrame>,
    task: tokio::task::JoinHandle<()>,
}

impl WsConn {
    /// Connects and completes `ClientHello` -> `ServerHello` handshake.
    pub(crate) async fn connect(
        deps: Arc<WsSessionDeps>,
        access_token: &str,
        device_id: Uuid,
        platform: proto::Platform,
    ) -> Self {
        let ((c2s_tx, c2s_rx), (s2c_tx, s2c_rx)) = (mpsc::channel(64), mpsc::channel(64));
        let mut transport = ChannelWsTransport(c2s_rx, s2c_tx);
        let task = tokio::spawn(async move { serve_websocket_session(&mut transport, deps).await });
        let mut ws = Self {
            tx: c2s_tx,
            rx: s2c_rx,
            task,
        };
        let hello = proto::ClientHello {
            protocol_version: CURRENT_PROTOCOL_VERSION,
            access_token: access_token.to_owned(),
            device_id: device_id.to_string(),
            platform: platform as i32,
            app_version: "0.2.0-test".to_owned(),
            supports_zstd: false,
            capabilities: Vec::new(),
        };
        ws.send(1, Body::ClientHello(hello)).await;
        ws.wait(|_, b| matches!(b, Body::ServerHello(_))).await;
        ws
    }

    /// Sends an encoded Binary WebSocket envelope with `correlation_id`.
    pub(crate) async fn send(&self, correlation_id: u64, body: Body) {
        let raw = codec::encode_envelope(
            correlation_id,
            0,
            proto::WirePayload { body: Some(body) },
            false,
        )
        .unwrap();
        self.tx.send(WsStreamFrame::Binary(raw)).await.unwrap();
    }

    /// Waits up to 24 frames (5s per frame) for a frame matching `predicate`.
    pub(crate) async fn wait<F: FnMut(u64, &Body) -> bool>(&mut self, mut predicate: F) {
        for _ in 0..24 {
            let frame = tokio::time::timeout(Duration::from_secs(5), self.rx.recv())
                .await
                .expect("ws frame timeout")
                .expect("ws stream open");
            let WsStreamFrame::Binary(bytes) = frame else {
                panic!("expected Binary frame")
            };
            let env = codec::decode_envelope(&bytes).expect("decode envelope");
            if predicate(env.correlation_id, env.payload.body.as_ref().unwrap()) {
                return;
            }
        }
        panic!("expected WS frame not received within 24 frames");
    }

    /// Waits for a specific 1-1 call signaling frame by `tag`, `call_id`, and optional `extra`.
    pub(crate) async fn expect_call(&mut self, tag: &str, call_id: &str, extra: &str) {
        self.wait(|_, b| match (tag, b) {
            ("invite", Body::CallInvite(m)) => m.call_id == call_id,
            ("cancel", Body::CallCancel(m)) => {
                m.call_id == call_id && (extra.is_empty() || m.reason == extra)
            }
            ("busy", Body::CallBusy(m)) => m.call_id == call_id,
            ("answer", Body::CallAnswer(m)) => m.call_id == call_id,
            ("elsewhere", Body::CallAnsweredElsewhere(m)) => {
                m.call_id == call_id && m.winning_device_id == extra
            }
            ("hangup", Body::CallHangup(m)) => m.call_id == call_id,
            ("timeout", Body::CallTimeout(m)) => m.call_id == call_id,
            _ => false,
        })
        .await;
    }

    /// Closes the client channel and awaits clean session task teardown.
    pub(crate) async fn close(self) {
        drop(self.tx);
        let _ = self.task.await;
    }
}
