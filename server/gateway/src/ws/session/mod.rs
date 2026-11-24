//! WebSocket session lifecycle: 5s `ClientHello` handshake, `EdDSA` JWT + `revoked_sessions` hook,
//! heartbeat `Ping`/`Pong`, `ForceLogout`, `ServerDraining`, and [`WsCommandDispatcher`] (`WP-03`).

mod dispatch;
mod frame_io;
mod handshake;
mod revocation;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::ws::{
    CloseFrame as AxumCloseFrame, Message as AxumWsMessage, WebSocket, WebSocketUpgrade,
};
use axum::response::IntoResponse;
use bytes::Bytes;
use metrics::counter;
use tracing::{debug, info};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::config::{DEFAULT_TTL_DAYS, RuntimeConfigStore};
use chat_common::security::Ed25519JwtCodec;

use dispatch::run_authenticated_loop;
pub use dispatch::{NoopCommandDispatcher, WsCommandDispatcher};
use frame_io::send_close_best_effort;
use handshake::perform_client_hello_handshake;
pub use handshake::{
    CLIENT_HELLO_TIMEOUT, DEFAULT_HEARTBEAT_INTERVAL_SECS, WS_CLOSE_GOING_AWAY,
    WS_CLOSE_MESSAGE_TOO_BIG, WS_CLOSE_NORMAL, WS_CLOSE_POLICY_VIOLATION,
    WS_CLOSE_UNSUPPORTED_DATA,
};
pub use revocation::{
    AllowAllRevocationChecker, AuthenticatedSession, CAPABILITY_E2EE_V1,
    CAPABILITY_QUIC_WEBTRANSPORT, CAPABILITY_SMART_HEARTBEAT, DEFAULT_SESSION_IDLE_TIMEOUT,
    MokaSessionRevocationCache, SMART_HEARTBEAT_IDLE_TIMEOUT, SessionCapabilities,
    SessionRevocationChecker,
};

use crate::ws::codec::MAX_WS_FRAME_BYTES;
use crate::ws::hub::{RegisteredSessionInfo, WsHub};

/// Shared dependencies injected into every WebSocket session (`WP-09` constructs once in `AppState`).
#[derive(Debug)]
pub struct WsSessionDeps {
    pub hub: Arc<WsHub>,
    pub jwt_codec: Arc<Ed25519JwtCodec>,
    pub revocation_checker: Arc<dyn SessionRevocationChecker>,
    pub dispatcher: Arc<dyn WsCommandDispatcher>,
    pub clock: Arc<dyn Clock>,
    pub config_store: Option<Arc<RuntimeConfigStore>>,
    pub handshake_timeout: Duration,
}

impl WsSessionDeps {
    /// Creates session dependencies with the mandatory 5-second `ClientHello` handshake timeout.
    #[must_use]
    pub fn new(
        hub: Arc<WsHub>,
        jwt_codec: Arc<Ed25519JwtCodec>,
        revocation_checker: Arc<dyn SessionRevocationChecker>,
        dispatcher: Arc<dyn WsCommandDispatcher>,
        clock: Arc<dyn Clock>,
        config_store: Option<Arc<RuntimeConfigStore>>,
    ) -> Self {
        Self {
            hub,
            jwt_codec,
            revocation_checker,
            dispatcher,
            clock,
            config_store,
            handshake_timeout: CLIENT_HELLO_TIMEOUT,
        }
    }

    pub(super) fn server_ttl_days(&self) -> u32 {
        let days = self
            .config_store
            .as_ref()
            .map_or(DEFAULT_TTL_DAYS, |store| store.load().server_ttl_days);
        u32::from(days)
    }
}

/// Minimal WebSocket frame abstraction allowing `serve_websocket_session` to drive both
/// production Axum [`WebSocket`]s and deterministic in-memory unit tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsStreamFrame {
    Binary(Bytes),
    Text,
    Ping(Bytes),
    Pong(Bytes),
    Close { code: u16, reason: String },
}

/// Async transport abstraction over a single WebSocket connection.
#[async_trait]
pub trait WsFrameTransport: Send {
    /// Receives the next WebSocket frame, or `None` when the peer closes the connection.
    async fn recv_frame(&mut self) -> Option<Result<WsStreamFrame, String>>;

    /// Sends a WebSocket frame to the peer.
    async fn send_frame(&mut self, frame: WsStreamFrame) -> Result<(), String>;
}

/// Axum [`WebSocket`] adapter implementing [`WsFrameTransport`].
pub struct AxumWsTransport {
    socket: WebSocket,
}

impl fmt::Debug for AxumWsTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AxumWsTransport").finish_non_exhaustive()
    }
}

impl AxumWsTransport {
    /// Wraps an upgraded Axum [`WebSocket`].
    #[must_use]
    pub const fn new(socket: WebSocket) -> Self {
        Self { socket }
    }
}

#[async_trait]
impl WsFrameTransport for AxumWsTransport {
    async fn recv_frame(&mut self) -> Option<Result<WsStreamFrame, String>> {
        let next = self.socket.recv().await?;
        Some(match next {
            Ok(AxumWsMessage::Binary(bytes)) => Ok(WsStreamFrame::Binary(bytes)),
            Ok(AxumWsMessage::Text(_)) => Ok(WsStreamFrame::Text),
            Ok(AxumWsMessage::Ping(bytes)) => Ok(WsStreamFrame::Ping(bytes)),
            Ok(AxumWsMessage::Pong(bytes)) => Ok(WsStreamFrame::Pong(bytes)),
            Ok(AxumWsMessage::Close(frame)) => {
                let (code, reason) = frame.map_or_else(
                    || (WS_CLOSE_NORMAL, String::new()),
                    |f| (f.code, f.reason.to_string()),
                );
                Ok(WsStreamFrame::Close { code, reason })
            }
            Err(err) => Err(err.to_string()),
        })
    }

    async fn send_frame(&mut self, frame: WsStreamFrame) -> Result<(), String> {
        let msg = match frame {
            WsStreamFrame::Binary(bytes) => AxumWsMessage::Binary(bytes),
            WsStreamFrame::Text => AxumWsMessage::Text(String::new().into()),
            WsStreamFrame::Ping(bytes) => AxumWsMessage::Ping(bytes),
            WsStreamFrame::Pong(bytes) => AxumWsMessage::Pong(bytes),
            WsStreamFrame::Close { code, reason } => AxumWsMessage::Close(Some(AxumCloseFrame {
                code,
                reason: reason.into(),
            })),
        };
        self.socket.send(msg).await.map_err(|err| err.to_string())
    }
}

/// Axum upgrade entry point ready for `WP-09` to mount at `GET /v1/ws`.
///
/// Configures `max_frame_size` and `max_message_size` to `MAX_WS_FRAME_BYTES` (256 KiB)
/// at the HTTP/WS upgrade layer as defense-in-depth before our codec check.
pub fn upgrade_ws_connection(ws: WebSocketUpgrade, deps: Arc<WsSessionDeps>) -> impl IntoResponse {
    ws.max_frame_size(MAX_WS_FRAME_BYTES)
        .max_message_size(MAX_WS_FRAME_BYTES)
        .on_upgrade(move |socket| async move {
            let mut transport = AxumWsTransport::new(socket);
            serve_websocket_session(&mut transport, deps).await;
        })
}

/// Drives a complete WebSocket session from 5-second `ClientHello` handshake through
/// authenticated messaging, `Ping`/`Pong`, `ForceLogout`, and `ServerDraining`.
pub async fn serve_websocket_session<T: WsFrameTransport>(
    transport: &mut T,
    deps: Arc<WsSessionDeps>,
) {
    let conn_id = Uuid::now_v7();

    if deps.hub.is_draining() {
        send_close_best_effort(transport, WS_CLOSE_GOING_AWAY, "server draining").await;
        return;
    }

    let Some(session) = perform_client_hello_handshake(transport, conn_id, &deps).await else {
        return;
    };

    let mut reg = deps.hub.register_connection(RegisteredSessionInfo {
        conn_id: session.conn_id,
        user_id: session.user_id,
        device_id: session.device_id,
        session_ver: session.session_ver,
        supports_zstd: session.supports_zstd,
    });

    deps.dispatcher.on_connected(&session).await;
    counter!("ws_sessions_authenticated_total").increment(1);
    log_session_authenticated(&session);

    run_authenticated_loop(transport, &session, &deps, &mut reg).await;

    deps.hub.unregister_connection(session.conn_id);
    deps.dispatcher.on_disconnected(&session).await;
    log_session_cleaned_up(&session);
}

fn log_session_authenticated(session: &AuthenticatedSession) {
    info!(
        service = "gateway",
        conn_id = %session.conn_id,
        user_id = %session.user_id,
        device_id = %session.device_id,
        protocol_version = session.protocol_version,
        supports_zstd = session.supports_zstd,
        e2ee_v1 = session.capabilities.e2ee_v1,
        quic_webtransport = session.capabilities.quic_webtransport,
        smart_heartbeat = session.capabilities.smart_heartbeat,
        "WebSocket session authenticated"
    );
}

fn log_session_cleaned_up(session: &AuthenticatedSession) {
    debug!(
        service = "gateway",
        conn_id = %session.conn_id,
        user_id = %session.user_id,
        "WebSocket session cleaned up"
    );
}

#[cfg(test)]
mod tests;
