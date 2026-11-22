//! WebSocket session lifecycle: 5s `ClientHello` handshake, `EdDSA` JWT + `revoked_sessions` hook,
//! heartbeat `Ping`/`Pong`, `ForceLogout`, `ServerDraining`, and [`WsCommandDispatcher`] (`WP-03`).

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
use moka::sync::Cache;
use tracing::{debug, info, warn};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::config::{DEFAULT_TTL_DAYS, MAX_TEXT_BYTES, RuntimeConfigStore};
use chat_common::error::{AppError, ErrorCode};
use chat_common::security::{Ed25519JwtCodec, Redacted};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::codec::{
    self, CURRENT_PROTOCOL_VERSION, MAX_WS_FRAME_BYTES, decode_envelope_async,
    encode_envelope_async,
};
use crate::ws::hub::{ForceCloseReason, RegisteredSessionInfo, WsHub};
use crate::ws::send_queue::{EnqueueError, FramePriority, OutboundFrame};

/// Mandatory timeout to receive `ClientHello` after WebSocket upgrade (5 seconds, `api-design.md` §2.1).
pub const CLIENT_HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// Default foreground heartbeat interval advertised in `ServerHello` (45 seconds, `api-design.md` §2.2).
pub const DEFAULT_HEARTBEAT_INTERVAL_SECS: u32 = 45;

/// Standard RFC 6455 WebSocket close status codes used by the gateway.
pub const WS_CLOSE_NORMAL: u16 = 1000;
pub const WS_CLOSE_GOING_AWAY: u16 = 1001;
pub const WS_CLOSE_UNSUPPORTED_DATA: u16 = 1003;
pub const WS_CLOSE_POLICY_VIOLATION: u16 = 1008;
pub const WS_CLOSE_MESSAGE_TOO_BIG: u16 = 1009;

/// Authenticated WebSocket session identity handed to [`WsCommandDispatcher`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedSession {
    pub conn_id: Uuid,
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub session_ver: u32,
    pub supports_zstd: bool,
    pub protocol_version: u32,
    pub platform: proto::Platform,
    pub app_version: String,
}

/// Hook checked during `ClientHello` and active sessions to enforce zero blind-window revocation
/// (`ADR-004`, `US-002`, `US-003`).
///
/// `WP-09` wires `WP-02`'s shared `moka` `revoked_sessions` cache into this trait.
pub trait SessionRevocationChecker: Send + Sync + fmt::Debug {
    /// Returns `true` if `(device_id, session_ver)` has been revoked and must be rejected.
    fn is_session_revoked(&self, device_id: Uuid, session_ver: u32) -> bool;
}

/// Default no-op revocation checker (allows all sessions; useful for isolated unit tests).
#[derive(Debug, Default, Clone, Copy)]
pub struct AllowAllRevocationChecker;

impl SessionRevocationChecker for AllowAllRevocationChecker {
    fn is_session_revoked(&self, _device_id: Uuid, _session_ver: u32) -> bool {
        false
    }
}

/// Ready-to-use `moka`-backed `revoked_sessions` cache (TTL 15m, max 50,000 entries per `ADR-004`).
#[derive(Clone)]
pub struct MokaSessionRevocationCache {
    cache: Cache<(Uuid, u32), ()>,
}

impl fmt::Debug for MokaSessionRevocationCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MokaSessionRevocationCache")
            .field("entry_count", &self.cache.entry_count())
            .finish()
    }
}

impl Default for MokaSessionRevocationCache {
    fn default() -> Self {
        Self::new(50_000, Duration::from_secs(900))
    }
}

impl MokaSessionRevocationCache {
    /// Creates a bounded TTL revocation cache (`max_capacity = 50_000`, `ttl = 15m` by default).
    #[must_use]
    pub fn new(max_capacity: u64, ttl: Duration) -> Self {
        let cache = Cache::builder()
            .max_capacity(max_capacity)
            .time_to_live(ttl)
            .build();
        Self { cache }
    }

    /// Marks `(device_id, session_ver)` as revoked immediately.
    pub fn mark_revoked(&self, device_id: Uuid, session_ver: u32) {
        self.cache.insert((device_id, session_ver), ());
    }
}

impl SessionRevocationChecker for MokaSessionRevocationCache {
    fn is_session_revoked(&self, device_id: Uuid, session_ver: u32) -> bool {
        self.cache.contains_key(&(device_id, session_ver))
    }
}

/// Clean boundary trait for `WP-09` to wire `chat-sync-engine` (watermark sync, seq allocator,
/// edit/revoke tombstones, group fanout, call signaling) into the WebSocket session loop.
#[async_trait]
pub trait WsCommandDispatcher: Send + Sync + fmt::Debug {
    /// Processes one authenticated client `WirePayload` and optionally returns a response payload
    /// that the session sends back with the matching `correlation_id`.
    async fn dispatch(
        &self,
        session: &AuthenticatedSession,
        correlation_id: u64,
        payload: proto::WirePayload,
    ) -> Result<Option<proto::WirePayload>, AppError>;

    /// Lifecycle callback invoked immediately after `ServerHello` and hub registration.
    async fn on_connected(&self, _session: &AuthenticatedSession) {}

    /// Lifecycle callback invoked once when the session closes for any reason.
    async fn on_disconnected(&self, _session: &AuthenticatedSession) {}
}

/// No-op command dispatcher returning `Ok(None)` (useful for handshake/lifecycle tests).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopCommandDispatcher;

#[async_trait]
impl WsCommandDispatcher for NoopCommandDispatcher {
    async fn dispatch(
        &self,
        _session: &AuthenticatedSession,
        _correlation_id: u64,
        _payload: proto::WirePayload,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        Ok(None)
    }
}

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

    fn server_ttl_days(&self) -> u32 {
        let days = self
            .config_store
            .as_ref()
            .map_or(DEFAULT_TTL_DAYS, |store| store.load().server_ttl_days);
        u32::from(days)
    }
}

/// Minimal WebSocket frame abstraction allowing `serve_websocket_stream` to drive both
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
        let _ = send_close_frame(transport, WS_CLOSE_GOING_AWAY, "server draining").await;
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
    info!(
        service = "gateway",
        conn_id = %session.conn_id,
        user_id = %session.user_id,
        device_id = %session.device_id,
        protocol_version = session.protocol_version,
        supports_zstd = session.supports_zstd,
        "WebSocket session authenticated"
    );

    run_authenticated_loop(transport, &session, &deps, &mut reg).await;

    deps.hub.unregister_connection(session.conn_id);
    deps.dispatcher.on_disconnected(&session).await;
    debug!(
        service = "gateway",
        conn_id = %session.conn_id,
        user_id = %session.user_id,
        "WebSocket session cleaned up"
    );
}

async fn perform_client_hello_handshake<T: WsFrameTransport>(
    transport: &mut T,
    conn_id: Uuid,
    deps: &WsSessionDeps,
) -> Option<AuthenticatedSession> {
    let handshake_fut = wait_for_client_hello_frame(transport);
    let raw_binary = match tokio::time::timeout(deps.handshake_timeout, handshake_fut).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(HandshakeTransportFailure::TextFrame)) => {
            let _ =
                send_close_frame(transport, WS_CLOSE_UNSUPPORTED_DATA, "binary frames only").await;
            return None;
        }
        Ok(Err(HandshakeTransportFailure::ClosedOrIo)) => return None,
        Err(_elapsed) => {
            warn!(
                service = "gateway",
                conn_id = %conn_id,
                timeout_ms = u64::try_from(deps.handshake_timeout.as_millis()).unwrap_or(5_000),
                "WebSocket ClientHello handshake timed out"
            );
            counter!("ws_handshake_failures_total", "reason" => "timeout").increment(1);
            let err = AppError::Auth {
                code: ErrorCode::Unauthenticated,
            };
            let _ = send_error_and_close(
                transport,
                0,
                &err,
                deps.clock.now_unix_millis(),
                false,
                WS_CLOSE_POLICY_VIOLATION,
                "ClientHello timeout",
            )
            .await;
            return None;
        }
    };

    let decoded = match decode_envelope_async(raw_binary).await {
        Ok(env) => env,
        Err(err) => {
            let close_code = if matches!(err, AppError::PayloadTooLarge { .. }) {
                WS_CLOSE_MESSAGE_TOO_BIG
            } else {
                WS_CLOSE_POLICY_VIOLATION
            };
            let _ = send_error_and_close(
                transport,
                0,
                &err,
                deps.clock.now_unix_millis(),
                false,
                close_code,
                err.error_code().as_str(),
            )
            .await;
            return None;
        }
    };

    let Some(wire_payload::Body::ClientHello(hello)) = decoded.payload.body else {
        let err = AppError::Auth {
            code: ErrorCode::Unauthenticated,
        };
        let _ = send_error_and_close(
            transport,
            decoded.correlation_id,
            &err,
            deps.clock.now_unix_millis(),
            false,
            WS_CLOSE_POLICY_VIOLATION,
            "expected ClientHello",
        )
        .await;
        return None;
    };

    validate_client_hello_and_reply(transport, conn_id, decoded.correlation_id, hello, deps).await
}

enum HandshakeTransportFailure {
    TextFrame,
    ClosedOrIo,
}

async fn wait_for_client_hello_frame<T: WsFrameTransport>(
    transport: &mut T,
) -> Result<Bytes, HandshakeTransportFailure> {
    loop {
        match transport.recv_frame().await {
            Some(Ok(WsStreamFrame::Binary(bytes))) => return Ok(bytes),
            Some(Ok(WsStreamFrame::Text)) => return Err(HandshakeTransportFailure::TextFrame),
            Some(Ok(WsStreamFrame::Ping(data))) => {
                let _ = transport.send_frame(WsStreamFrame::Pong(data)).await;
            }
            Some(Ok(WsStreamFrame::Pong(_))) => {}
            Some(Ok(WsStreamFrame::Close { .. }) | Err(_)) | None => {
                return Err(HandshakeTransportFailure::ClosedOrIo);
            }
        }
    }
}

fn verify_client_hello_auth(
    conn_id: Uuid,
    hello: &proto::ClientHello,
    deps: &WsSessionDeps,
) -> Result<chat_common::security::AccessTokenClaims, (&'static str, AppError)> {
    if hello.protocol_version != CURRENT_PROTOCOL_VERSION {
        warn!(
            service = "gateway",
            conn_id = %conn_id,
            client_protocol_version = hello.protocol_version,
            expected_protocol_version = CURRENT_PROTOCOL_VERSION,
            "rejecting WebSocket client with unsupported protocol_version"
        );
        return Err(("upgrade_required", AppError::UpgradeRequired));
    }

    // Wrap JWT immediately in Redacted<String> so it is zeroized on drop and never logged.
    let redacted_token = Redacted::new(hello.access_token.clone());
    let claims = deps
        .jwt_codec
        .verify_access_token(redacted_token.expose(), deps.clock.now_unix_secs())
        .map_err(|err| ("jwt_invalid", err))?;
    drop(redacted_token);

    if Uuid::parse_str(&hello.device_id).ok() != Some(claims.did) {
        return Err((
            "device_mismatch",
            AppError::Auth {
                code: ErrorCode::Unauthenticated,
            },
        ));
    }

    if deps
        .revocation_checker
        .is_session_revoked(claims.did, claims.sver)
    {
        warn!(
            service = "gateway",
            conn_id = %conn_id,
            user_id = %claims.sub,
            device_id = %claims.did,
            session_ver = claims.sver,
            "rejecting revoked WebSocket session during ClientHello"
        );
        return Err((
            "session_revoked",
            AppError::Auth {
                code: ErrorCode::SessionRevoked,
            },
        ));
    }

    Ok(claims)
}

async fn validate_client_hello_and_reply<T: WsFrameTransport>(
    transport: &mut T,
    conn_id: Uuid,
    correlation_id: u64,
    hello: proto::ClientHello,
    deps: &WsSessionDeps,
) -> Option<AuthenticatedSession> {
    let now_ms = deps.clock.now_unix_millis();
    let claims = match verify_client_hello_auth(conn_id, &hello, deps) {
        Ok(claims) => claims,
        Err((metric_reason, err)) => {
            counter!("ws_handshake_failures_total", "reason" => metric_reason).increment(1);
            let _ = send_error_and_close(
                transport,
                correlation_id,
                &err,
                now_ms,
                false,
                WS_CLOSE_POLICY_VIOLATION,
                err.error_code().as_str(),
            )
            .await;
            return None;
        }
    };

    let server_hello = proto::WirePayload {
        body: Some(wire_payload::Body::ServerHello(proto::ServerHello {
            negotiated_version: CURRENT_PROTOCOL_VERSION,
            server_time_ms: now_ms,
            heartbeat_interval_secs: DEFAULT_HEARTBEAT_INTERVAL_SECS,
            max_text_bytes: MAX_TEXT_BYTES,
            max_ws_frame_bytes: u32::try_from(MAX_WS_FRAME_BYTES).unwrap_or(262_144),
            server_ttl_days: deps.server_ttl_days(),
        })),
    };

    let encoded_hello = match encode_envelope_async(
        correlation_id,
        now_ms,
        server_hello,
        hello.supports_zstd,
    )
    .await
    {
        Ok(bytes) => bytes,
        Err(err) => {
            warn!(
                service = "gateway",
                conn_id = %conn_id,
                error_code = err.error_code().as_str(),
                "failed to encode ServerHello"
            );
            return None;
        }
    };

    if transport
        .send_frame(WsStreamFrame::Binary(encoded_hello))
        .await
        .is_err()
    {
        return None;
    }

    let platform =
        proto::Platform::try_from(hello.platform).unwrap_or(proto::Platform::Unspecified);
    Some(AuthenticatedSession {
        conn_id,
        user_id: claims.sub,
        device_id: claims.did,
        session_ver: claims.sver,
        supports_zstd: hello.supports_zstd,
        protocol_version: CURRENT_PROTOCOL_VERSION,
        platform,
        app_version: hello.app_version,
    })
}

async fn run_authenticated_loop<T: WsFrameTransport>(
    transport: &mut T,
    session: &AuthenticatedSession,
    deps: &WsSessionDeps,
    reg: &mut crate::ws::hub::ConnectionRegistration,
) {
    loop {
        tokio::select! {
            biased;
            changed = reg.force_close_rx.changed() => {
                if changed.is_ok() {
                    let reason = reg.force_close_rx.borrow().clone();
                    if let Some(close_reason) = reason {
                        let (code, text) = match close_reason {
                            ForceCloseReason::ForceLogout { code } => {
                                (WS_CLOSE_POLICY_VIOLATION, code.as_str())
                            }
                            ForceCloseReason::ShutdownDeadlineElapsed => {
                                (WS_CLOSE_GOING_AWAY, "shutdown deadline")
                            }
                        };
                        let _ = send_close_frame(transport, code, text).await;
                        break;
                    }
                }
            }
            outbound = reg.receiver.recv() => {
                if let Some(frame) = outbound {
                    let should_close = frame.close_after_send;
                    if transport.send_frame(WsStreamFrame::Binary(frame.bytes)).await.is_err() {
                        break;
                    }
                    if should_close {
                        let _ = send_close_frame(transport, WS_CLOSE_POLICY_VIOLATION, "session closed").await;
                        break;
                    }
                } else {
                    let (code, reason) = if reg.receiver.was_evicted_slow_consumer() {
                        (WS_CLOSE_POLICY_VIOLATION, "slow consumer")
                    } else {
                        (WS_CLOSE_GOING_AWAY, "closing")
                    };
                    let _ = send_close_frame(transport, code, reason).await;
                    break;
                }
            }
            inbound = transport.recv_frame() => {
                match inbound {
                    Some(Ok(WsStreamFrame::Binary(raw))) => {
                        let keep_going = handle_inbound_binary(transport, session, deps, reg, raw).await;
                        if !keep_going {
                            break;
                        }
                    }
                    Some(Ok(WsStreamFrame::Text)) => {
                        let _ = send_close_frame(transport, WS_CLOSE_UNSUPPORTED_DATA, "binary frames only").await;
                        break;
                    }
                    Some(Ok(WsStreamFrame::Ping(data))) => {
                        if transport.send_frame(WsStreamFrame::Pong(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(WsStreamFrame::Pong(_))) => {}
                    Some(Ok(WsStreamFrame::Close { .. }) | Err(_)) | None => break,
                }
            }
        }
    }
}

async fn handle_inbound_binary<T: WsFrameTransport>(
    transport: &mut T,
    session: &AuthenticatedSession,
    deps: &WsSessionDeps,
    reg: &crate::ws::hub::ConnectionRegistration,
    raw: Bytes,
) -> bool {
    let decoded = match decode_envelope_async(raw).await {
        Ok(env) => env,
        Err(err) => {
            let now_ms = deps.clock.now_unix_millis();
            if matches!(err, AppError::PayloadTooLarge { .. }) {
                let _ = send_error_and_close(
                    transport,
                    0,
                    &err,
                    now_ms,
                    session.supports_zstd,
                    WS_CLOSE_MESSAGE_TOO_BIG,
                    "PAYLOAD_TOO_LARGE",
                )
                .await;
                return false;
            }
            return enqueue_error_frame(reg, 0, &err, now_ms, session.supports_zstd).await;
        }
    };

    if deps
        .revocation_checker
        .is_session_revoked(session.device_id, session.session_ver)
    {
        let err = AppError::Auth {
            code: ErrorCode::SessionRevoked,
        };
        let _ = send_error_and_close(
            transport,
            decoded.correlation_id,
            &err,
            deps.clock.now_unix_millis(),
            session.supports_zstd,
            WS_CLOSE_POLICY_VIOLATION,
            "SESSION_REVOKED",
        )
        .await;
        return false;
    }

    dispatch_decoded_envelope(session, deps, reg, decoded).await
}

async fn dispatch_decoded_envelope(
    session: &AuthenticatedSession,
    deps: &WsSessionDeps,
    reg: &crate::ws::hub::ConnectionRegistration,
    decoded: codec::DecodedEnvelope,
) -> bool {
    match &decoded.payload.body {
        Some(wire_payload::Body::Ping(ping_req)) => {
            let now_ms = deps.clock.now_unix_millis();
            let reply_payload = proto::WirePayload {
                body: Some(wire_payload::Body::Pong(proto::Pong {
                    seq: ping_req.seq,
                    server_time_ms: now_ms,
                })),
            };
            return enqueue_reply(
                reg,
                decoded.correlation_id,
                now_ms,
                reply_payload,
                session.supports_zstd,
                FramePriority::Control,
            )
            .await;
        }
        Some(wire_payload::Body::Pong(_)) => return true,
        Some(
            wire_payload::Body::SendMessageRequest(_)
            | wire_payload::Body::EditMessageRequest(_)
            | wire_payload::Body::RevokeMessageRequest(_),
        ) if deps.hub.is_draining() => {
            let err = AppError::ExternalUnavailable {
                service: "gateway_draining",
            };
            return enqueue_error_frame(
                reg,
                decoded.correlation_id,
                &err,
                deps.clock.now_unix_millis(),
                session.supports_zstd,
            )
            .await;
        }
        _ => {}
    }

    let _in_flight = deps.hub.track_in_flight();
    match deps
        .dispatcher
        .dispatch(session, decoded.correlation_id, decoded.payload)
        .await
    {
        Ok(Some(reply)) => {
            let priority = if codec::is_typing_indicator(&reply) {
                FramePriority::DroppableTyping
            } else {
                FramePriority::Normal
            };
            enqueue_reply(
                reg,
                decoded.correlation_id,
                deps.clock.now_unix_millis(),
                reply,
                session.supports_zstd,
                priority,
            )
            .await
        }
        Ok(None) => true,
        Err(err) => {
            enqueue_error_frame(
                reg,
                decoded.correlation_id,
                &err,
                deps.clock.now_unix_millis(),
                session.supports_zstd,
            )
            .await
        }
    }
}

async fn enqueue_reply(
    reg: &crate::ws::hub::ConnectionRegistration,
    correlation_id: u64,
    sent_at_ms: i64,
    payload: proto::WirePayload,
    supports_zstd: bool,
    priority: FramePriority,
) -> bool {
    let Ok(bytes) = encode_envelope_async(correlation_id, sent_at_ms, payload, supports_zstd).await
    else {
        return true;
    };
    !matches!(
        reg.sender.try_enqueue(OutboundFrame::new(bytes, priority)),
        Err(EnqueueError::SlowConsumerPerConnCap { .. }
            | EnqueueError::SlowConsumerGlobalCap { .. }
            | EnqueueError::Closed)
    )
}

async fn enqueue_error_frame(
    reg: &crate::ws::hub::ConnectionRegistration,
    correlation_id: u64,
    err: &AppError,
    sent_at_ms: i64,
    supports_zstd: bool,
) -> bool {
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::ErrorFrame(err.to_proto_error_frame())),
    };
    enqueue_reply(
        reg,
        correlation_id,
        sent_at_ms,
        payload,
        supports_zstd,
        FramePriority::Control,
    )
    .await
}

async fn send_error_and_close<T: WsFrameTransport>(
    transport: &mut T,
    correlation_id: u64,
    err: &AppError,
    sent_at_ms: i64,
    supports_zstd: bool,
    close_code: u16,
    close_reason: &str,
) -> Result<(), String> {
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::ErrorFrame(err.to_proto_error_frame())),
    };
    if let Ok(bytes) =
        encode_envelope_async(correlation_id, sent_at_ms, payload, supports_zstd).await
    {
        let _ = transport.send_frame(WsStreamFrame::Binary(bytes)).await;
    }
    send_close_frame(transport, close_code, close_reason).await
}

async fn send_close_frame<T: WsFrameTransport>(
    transport: &mut T,
    code: u16,
    reason: &str,
) -> Result<(), String> {
    transport
        .send_frame(WsStreamFrame::Close {
            code,
            reason: reason.to_owned(),
        })
        .await
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use async_trait::async_trait;
    use bytes::Bytes;
    use chrono::{TimeZone, Utc};
    use prost::Message as _;
    use tokio::sync::mpsc;
    use uuid::Uuid;

    use chat_common::clock::{Clock as _, FixedClock};
    use chat_common::error::{AppError, ErrorCode};
    use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
    use chat_proto::v1 as proto;
    use chat_proto::v1::wire_payload;

    use super::{
        AllowAllRevocationChecker, AuthenticatedSession, CLIENT_HELLO_TIMEOUT,
        MokaSessionRevocationCache, NoopCommandDispatcher, WS_CLOSE_MESSAGE_TOO_BIG,
        WS_CLOSE_POLICY_VIOLATION, WS_CLOSE_UNSUPPORTED_DATA, WsCommandDispatcher,
        WsFrameTransport, WsSessionDeps, WsStreamFrame, serve_websocket_session,
    };
    use crate::ws::codec::{
        CURRENT_PROTOCOL_VERSION, MAX_DECOMPRESSED_BYTES, ZSTD_COMPRESSION_LEVEL,
    };
    use crate::ws::hub::WsHub;

    struct DuplexTransport {
        rx: mpsc::Receiver<WsStreamFrame>,
        tx: mpsc::Sender<WsStreamFrame>,
    }

    #[async_trait]
    impl WsFrameTransport for DuplexTransport {
        async fn recv_frame(&mut self) -> Option<Result<WsStreamFrame, String>> {
            self.rx.recv().await.map(Ok)
        }

        async fn send_frame(&mut self, frame: WsStreamFrame) -> Result<(), String> {
            self.tx.send(frame).await.map_err(|err| err.to_string())
        }
    }

    fn make_duplex_pair() -> (
        DuplexTransport,
        mpsc::Sender<WsStreamFrame>,
        mpsc::Receiver<WsStreamFrame>,
    ) {
        let (c2s_tx, c2s_rx) = mpsc::channel(32);
        let (s2c_tx, s2c_rx) = mpsc::channel(32);
        (
            DuplexTransport {
                rx: c2s_rx,
                tx: s2c_tx,
            },
            c2s_tx,
            s2c_rx,
        )
    }

    #[derive(Debug)]
    struct EchoDispatcher;

    #[async_trait]
    impl WsCommandDispatcher for EchoDispatcher {
        async fn dispatch(
            &self,
            _session: &AuthenticatedSession,
            _correlation_id: u64,
            payload: proto::WirePayload,
        ) -> Result<Option<proto::WirePayload>, AppError> {
            if let Some(wire_payload::Body::SendMessageRequest(req)) = payload.body {
                return Ok(Some(proto::WirePayload {
                    body: Some(wire_payload::Body::SendMessageAck(proto::SendMessageAck {
                        conversation_id: req.conversation_id,
                        client_msg_id: req.client_msg_id,
                        server_msg_id: "srv-1".to_owned(),
                        timeline_epoch: 1,
                        seq_id: 1,
                        created_at_ms: 1_763_769_600_000,
                        is_duplicate: false,
                    })),
                }));
            }
            Ok(None)
        }
    }

    fn build_test_deps(
        revocation: Arc<dyn super::SessionRevocationChecker>,
        dispatcher: Arc<dyn WsCommandDispatcher>,
        handshake_timeout: Duration,
    ) -> (Arc<WsSessionDeps>, Arc<Ed25519JwtCodec>, Arc<FixedClock>) {
        let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
        let clock = Arc::new(FixedClock::new(start));
        let jwt_codec = Arc::new(Ed25519JwtCodec::from_seed(
            [42_u8; 32],
            "chat-server",
            "chat-client",
        ));
        let hub = Arc::new(WsHub::new(
            None,
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        ));
        let mut deps = WsSessionDeps::new(
            hub,
            Arc::clone(&jwt_codec),
            revocation,
            dispatcher,
            Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
            None,
        );
        deps.handshake_timeout = handshake_timeout;
        (Arc::new(deps), jwt_codec, clock)
    }

    fn extract_binary(frame: WsStreamFrame) -> Bytes {
        let maybe_bytes = match frame {
            WsStreamFrame::Binary(bytes) => Some(bytes),
            _ => None,
        };
        maybe_bytes.expect("expected binary WebSocket frame")
    }

    fn make_client_hello_wire(
        correlation_id: u64,
        protocol_version: u32,
        token: &str,
        device_id: Uuid,
        now_ms: i64,
    ) -> Bytes {
        let hello = proto::WirePayload {
            body: Some(wire_payload::Body::ClientHello(proto::ClientHello {
                protocol_version,
                access_token: token.to_owned(),
                device_id: device_id.to_string(),
                platform: proto::Platform::Linux as i32,
                app_version: "0.1.0".to_owned(),
                supports_zstd: true,
                capabilities: vec![],
            })),
        };
        crate::ws::codec::encode_envelope(correlation_id, now_ms, hello, false).unwrap()
    }

    #[tokio::test]
    async fn client_hello_timeout_5s_sends_unauthenticated_error_and_closes() {
        // Arrange: assert default timeout constant is 5s and verify timeout behavior deterministically
        assert_eq!(CLIENT_HELLO_TIMEOUT, Duration::from_secs(5));
        let (mut server_transport, _client_tx, mut client_rx) = make_duplex_pair();
        let (deps, _jwt, _clock) = build_test_deps(
            Arc::new(AllowAllRevocationChecker),
            Arc::new(NoopCommandDispatcher),
            Duration::from_millis(80),
        );

        let server_task = tokio::spawn(async move {
            serve_websocket_session(&mut server_transport, deps).await;
        });

        // Act: client remains silent past the ClientHello deadline
        let first = client_rx.recv().await.expect("must receive ErrorFrame");
        let second = client_rx.recv().await.expect("must receive Close frame");
        server_task.await.expect("session exits cleanly");

        // Assert
        let decoded =
            crate::ws::codec::decode_envelope(&extract_binary(first)).expect("decode ErrorFrame");
        assert!(matches!(
            decoded.payload.body,
            Some(wire_payload::Body::ErrorFrame(ref ef))
                if ef.code == proto::ErrorCode::Unauthenticated as i32
        ));
        assert!(matches!(
            second,
            WsStreamFrame::Close {
                code: WS_CLOSE_POLICY_VIOLATION,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn client_hello_wrong_protocol_version_returns_upgrade_required() {
        // Arrange
        let (mut server_transport, client_tx, mut client_rx) = make_duplex_pair();
        let (deps, jwt, clock) = build_test_deps(
            Arc::new(AllowAllRevocationChecker),
            Arc::new(NoopCommandDispatcher),
            CLIENT_HELLO_TIMEOUT,
        );
        let user_id = Uuid::now_v7();
        let device_id = Uuid::now_v7();
        let token = jwt
            .issue_access_token(
                user_id,
                device_id,
                1,
                clock.now_unix_secs(),
                ACCESS_TOKEN_TTL_SECS,
            )
            .unwrap();
        let raw = make_client_hello_wire(7, 99, token.expose(), device_id, clock.now_unix_millis());

        let server_task = tokio::spawn(async move {
            serve_websocket_session(&mut server_transport, deps).await;
        });

        // Act
        client_tx.send(WsStreamFrame::Binary(raw)).await.unwrap();
        let first = client_rx.recv().await.expect("ErrorFrame");
        let second = client_rx.recv().await.expect("Close frame");
        server_task.await.unwrap();

        // Assert
        let decoded = crate::ws::codec::decode_envelope(&extract_binary(first)).unwrap();
        assert_eq!(decoded.correlation_id, 7);
        assert!(matches!(
            decoded.payload.body,
            Some(wire_payload::Body::ErrorFrame(ref ef))
                if ef.code == proto::ErrorCode::UpgradeRequired as i32
        ));
        assert!(matches!(
            second,
            WsStreamFrame::Close {
                code: WS_CLOSE_POLICY_VIOLATION,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn client_hello_revoked_session_is_rejected_immediately() {
        // Arrange
        let revocation = Arc::new(MokaSessionRevocationCache::default());
        let user_id = Uuid::now_v7();
        let device_id = Uuid::now_v7();
        revocation.mark_revoked(device_id, 4);

        let (mut server_transport, client_tx, mut client_rx) = make_duplex_pair();
        let (deps, jwt, clock) = build_test_deps(
            revocation,
            Arc::new(NoopCommandDispatcher),
            CLIENT_HELLO_TIMEOUT,
        );
        let token = jwt
            .issue_access_token(
                user_id,
                device_id,
                4,
                clock.now_unix_secs(),
                ACCESS_TOKEN_TTL_SECS,
            )
            .unwrap();
        let raw = make_client_hello_wire(
            8,
            CURRENT_PROTOCOL_VERSION,
            token.expose(),
            device_id,
            clock.now_unix_millis(),
        );

        let server_task = tokio::spawn(async move {
            serve_websocket_session(&mut server_transport, deps).await;
        });

        // Act
        client_tx.send(WsStreamFrame::Binary(raw)).await.unwrap();
        let first = client_rx.recv().await.expect("ErrorFrame");
        server_task.await.unwrap();

        // Assert
        let decoded = crate::ws::codec::decode_envelope(&extract_binary(first)).unwrap();
        assert!(matches!(
            decoded.payload.body,
            Some(wire_payload::Body::ErrorFrame(ref ef))
                if ef.code == proto::ErrorCode::SessionRevoked as i32
        ));
    }

    async fn recv_decoded(
        client_rx: &mut mpsc::Receiver<WsStreamFrame>,
    ) -> crate::ws::codec::DecodedEnvelope {
        let frame = client_rx.recv().await.expect("must receive binary frame");
        crate::ws::codec::decode_envelope(&extract_binary(frame)).expect("decode envelope")
    }

    #[tokio::test]
    async fn authenticated_session_handles_hello_ping_dispatch_and_force_logout() {
        // Arrange
        let (mut server_transport, client_tx, mut client_rx) = make_duplex_pair();
        let (deps, jwt, clock) = build_test_deps(
            Arc::new(AllowAllRevocationChecker),
            Arc::new(EchoDispatcher),
            CLIENT_HELLO_TIMEOUT,
        );
        let hub = Arc::clone(&deps.hub);
        let user_id = Uuid::now_v7();
        let device_id = Uuid::now_v7();
        let token = jwt
            .issue_access_token(
                user_id,
                device_id,
                1,
                clock.now_unix_secs(),
                ACCESS_TOKEN_TTL_SECS,
            )
            .unwrap();
        let server_task = tokio::spawn(async move {
            serve_websocket_session(&mut server_transport, deps).await;
        });

        // Act 1: ClientHello -> ServerHello
        let hello_bytes = make_client_hello_wire(
            1,
            CURRENT_PROTOCOL_VERSION,
            token.expose(),
            device_id,
            clock.now_unix_millis(),
        );
        client_tx
            .send(WsStreamFrame::Binary(hello_bytes))
            .await
            .unwrap();
        let server_hello = recv_decoded(&mut client_rx).await;
        assert!(matches!(
            server_hello.payload.body,
            Some(wire_payload::Body::ServerHello(ref sh))
                if sh.negotiated_version == CURRENT_PROTOCOL_VERSION
                    && sh.heartbeat_interval_secs == 45
        ));

        // Act 2: Ping -> Pong
        let ping_req = proto::WirePayload {
            body: Some(wire_payload::Body::Ping(proto::Ping { seq: 42 })),
        };
        let heartbeat_wire =
            crate::ws::codec::encode_envelope(2, clock.now_unix_millis(), ping_req, true).unwrap();
        client_tx
            .send(WsStreamFrame::Binary(heartbeat_wire))
            .await
            .unwrap();
        let reply_env = recv_decoded(&mut client_rx).await;
        assert!(matches!(
            reply_env.payload.body,
            Some(wire_payload::Body::Pong(ref p)) if p.seq == 42
        ));

        // Act 3: SendMessageRequest -> WsCommandDispatcher -> SendMessageAck
        let send_req = proto::WirePayload {
            body: Some(wire_payload::Body::SendMessageRequest(
                proto::SendMessageRequest {
                    conversation_id: "c-1".to_owned(),
                    client_msg_id: "m-1".to_owned(),
                    body_text: "hello".to_owned(),
                    ..proto::SendMessageRequest::default()
                },
            )),
        };
        let send_bytes =
            crate::ws::codec::encode_envelope(3, clock.now_unix_millis(), send_req, true).unwrap();
        client_tx
            .send(WsStreamFrame::Binary(send_bytes))
            .await
            .unwrap();
        let ack = recv_decoded(&mut client_rx).await;
        assert_eq!(ack.correlation_id, 3);
        assert!(matches!(
            ack.payload.body,
            Some(wire_payload::Body::SendMessageAck(ref a)) if a.server_msg_id == "srv-1"
        ));

        // Act 4: Hub triggers ForceLogout -> client receives ForceLogout + Close
        assert_eq!(
            hub.force_logout(
                user_id,
                Some(device_id),
                ErrorCode::SessionRevoked,
                1,
                "USER_LOGOUT",
            ),
            1
        );
        let fl = recv_decoded(&mut client_rx).await;
        assert!(matches!(
            fl.payload.body,
            Some(wire_payload::Body::ForceLogout(ref f)) if f.reason == "USER_LOGOUT"
        ));
        assert!(matches!(
            client_rx.recv().await.unwrap(),
            WsStreamFrame::Close {
                code: WS_CLOSE_POLICY_VIOLATION,
                ..
            }
        ));

        server_task.await.unwrap();
        assert_eq!(hub.active_connections(), 0);
        assert_eq!(hub.global_buffer().current_bytes(), 0);
    }

    #[tokio::test]
    async fn text_frame_and_zip_bomb_close_session_with_standard_ws_codes() {
        // Arrange 1: Text frame during handshake -> 1003 Unsupported Data
        let (mut server_t1, sender_one, mut receiver_one) = make_duplex_pair();
        let (deps1, _, _) = build_test_deps(
            Arc::new(AllowAllRevocationChecker),
            Arc::new(NoopCommandDispatcher),
            CLIENT_HELLO_TIMEOUT,
        );
        let t1 = tokio::spawn(async move {
            serve_websocket_session(&mut server_t1, deps1).await;
        });

        sender_one.send(WsStreamFrame::Text).await.unwrap();
        let close1 = receiver_one.recv().await.unwrap();
        t1.await.unwrap();
        assert!(matches!(
            close1,
            WsStreamFrame::Close {
                code: WS_CLOSE_UNSUPPORTED_DATA,
                ..
            }
        ));

        // Arrange 2: Zip-bomb > 1 MiB during handshake -> ErrorFrame(PAYLOAD_TOO_LARGE) + 1009
        let (mut server_t2, sender_two, mut receiver_two) = make_duplex_pair();
        let (deps2, _, _) = build_test_deps(
            Arc::new(AllowAllRevocationChecker),
            Arc::new(NoopCommandDispatcher),
            CLIENT_HELLO_TIMEOUT,
        );
        let t2 = tokio::spawn(async move {
            serve_websocket_session(&mut server_t2, deps2).await;
        });
        let bomb_zstd = zstd::bulk::compress(
            &vec![0_u8; MAX_DECOMPRESSED_BYTES + 4096],
            ZSTD_COMPRESSION_LEVEL,
        )
        .unwrap();
        let bomb_env = Bytes::from(
            proto::WireEnvelope {
                correlation_id: 5,
                sent_at_ms: 0,
                transport: Some(proto::wire_envelope::Transport::ZstdPayload(bomb_zstd)),
            }
            .encode_to_vec(),
        );

        sender_two
            .send(WsStreamFrame::Binary(bomb_env))
            .await
            .unwrap();
        let err_env =
            crate::ws::codec::decode_envelope(&extract_binary(receiver_two.recv().await.unwrap()))
                .unwrap();
        let close2 = receiver_two.recv().await.unwrap();
        t2.await.unwrap();

        assert!(matches!(
            err_env.payload.body,
            Some(wire_payload::Body::ErrorFrame(ref ef))
                if ef.code == proto::ErrorCode::PayloadTooLarge as i32
        ));
        assert!(matches!(
            close2,
            WsStreamFrame::Close {
                code: WS_CLOSE_MESSAGE_TOO_BIG,
                ..
            }
        ));
    }
}
