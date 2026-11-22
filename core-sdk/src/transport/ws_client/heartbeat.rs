//! Application-level WebSocket `Ping`/`Pong` heartbeat helpers (`api-design.md` §2.1).

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use tokio::sync::mpsc;
use tracing::debug;

use crate::transport::{CoreErrorCode, TransportError};

use super::codec::encode_envelope_async;
use super::connection::{OutboundCmd, WsClientHandle, WsTransport};

impl WsClientHandle {
    /// Sends an application-level `Ping` frame and awaits the paired `Pong`.
    pub async fn send_ping(&self, seq: u64) -> Result<proto::Pong, TransportError> {
        let reply = self
            .send_request(proto::WirePayload {
                body: Some(wire_payload::Body::Ping(proto::Ping { seq })),
            })
            .await?;
        match reply.body {
            Some(wire_payload::Body::Pong(pong)) => Ok(pong),
            _ => Err(TransportError::new(
                CoreErrorCode::Internal,
                "unexpected reply payload for Ping",
            )),
        }
    }
}

/// Encodes and enqueues a `Pong` reply for a server-initiated application `Ping`.
pub(super) async fn respond_to_inbound_ping(
    correlation_id: u64,
    ping: proto::Ping,
    outbound_tx: &mpsc::Sender<OutboundCmd>,
    supports_zstd: bool,
) {
    debug!(
        target: "core_sdk::transport::ws_client",
        seq = ping.seq,
        "responding to application Ping with Pong"
    );
    let now_ms = Utc::now().timestamp_millis();
    let pong_payload = proto::WirePayload {
        body: Some(wire_payload::Body::Pong(proto::Pong {
            seq: ping.seq,
            server_time_ms: now_ms,
        })),
    };
    if let Ok(wire) =
        encode_envelope_async(correlation_id, now_ms, pong_payload, supports_zstd).await
    {
        let _ = outbound_tx.try_send(OutboundCmd::Frame(wire));
    }
}
