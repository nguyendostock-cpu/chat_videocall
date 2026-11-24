//! QUIC endpoint bootstrap, 0-RTT/1-RTT connection establishment, and `ClientHello`/`ServerHello` handshake.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use tokio::time::timeout;

use crate::transport::ws_client::{
    CURRENT_PROTOCOL_VERSION, decode_envelope_async, encode_envelope_async,
};
use crate::transport::{CoreErrorCode, TransportError};

use super::config::QuicClientConfig;
use super::framing::{ZeroRttReplayGuard, read_framed_envelope, write_framed_envelope};

pub(super) fn create_client_endpoint(
    remote: SocketAddr,
    client_cfg: quinn::ClientConfig,
) -> Result<quinn::Endpoint, TransportError> {
    let bind_addr = match remote.ip() {
        IpAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
        IpAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
    };
    let mut endpoint = quinn::Endpoint::client(bind_addr).map_err(|err| {
        TransportError::new(
            CoreErrorCode::ServiceUnavailable,
            format!("failed to bind QUIC UDP client endpoint: {err}"),
        )
    })?;
    endpoint.set_default_client_config(client_cfg);
    Ok(endpoint)
}

pub(super) async fn establish_quic_connection(
    endpoint: &quinn::Endpoint,
    config: &QuicClientConfig,
) -> Result<(quinn::Connection, bool, Option<quinn::ZeroRttAccepted>), TransportError> {
    let connecting = endpoint
        .connect(config.server_addr, &config.server_name)
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                format!("QUIC connect initiation failed: {err}"),
            )
        })?;

    if config.enable_zero_rtt {
        match connecting.into_0rtt() {
            Ok((conn, accepted)) => return Ok((conn, true, Some(accepted))),
            Err(retry_connecting) => {
                let conn = await_1rtt_connect(retry_connecting, config.connect_timeout).await?;
                return Ok((conn, false, None));
            }
        }
    }

    let conn = await_1rtt_connect(connecting, config.connect_timeout).await?;
    Ok((conn, false, None))
}

pub(super) async fn open_and_handshake(
    connection: &quinn::Connection,
    config: &QuicClientConfig,
    replay_guard: &ZeroRttReplayGuard,
    zero_rtt_waiter: Option<quinn::ZeroRttAccepted>,
) -> Result<(quinn::SendStream, quinn::RecvStream), TransportError> {
    let (mut send, recv) = timeout(config.connect_timeout, connection.open_bi())
        .await
        .map_err(|_| {
            TransportError::new(CoreErrorCode::ServiceUnavailable, "QUIC open_bi timed out")
        })?
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                format!("QUIC open_bi failed: {err}"),
            )
        })?;

    let client_hello = proto::WirePayload {
        body: Some(wire_payload::Body::ClientHello(proto::ClientHello {
            protocol_version: CURRENT_PROTOCOL_VERSION,
            access_token: config.access_token.expose().to_owned(),
            device_id: config.device_id.clone(),
            platform: config.platform as i32,
            app_version: config.app_version.clone(),
            supports_zstd: config.supports_zstd,
            capabilities: config.capabilities.clone(),
        })),
    };
    if zero_rtt_waiter.is_some() {
        let _ = replay_guard.enforce(&client_hello)?;
    }

    let hello_wire =
        encode_envelope_async(1, Utc::now().timestamp_millis(), client_hello, false).await?;
    timeout(
        config.connect_timeout,
        write_framed_envelope(&mut send, &hello_wire),
    )
    .await
    .map_err(|_| {
        TransportError::new(
            CoreErrorCode::ServiceUnavailable,
            "QUIC ClientHello send timed out",
        )
    })??;

    if let Some(accepted) = zero_rtt_waiter {
        let _ = timeout(config.connect_timeout, accepted).await;
    }
    Ok((send, recv))
}

pub(super) async fn await_server_hello(
    recv: &mut quinn::RecvStream,
    handshake_timeout: Duration,
) -> Result<proto::ServerHello, TransportError> {
    let raw = timeout(handshake_timeout, read_framed_envelope(recv))
        .await
        .map_err(|_| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "QUIC ServerHello timed out",
            )
        })??;
    let decoded = decode_envelope_async(raw).await?;
    match decoded.payload.body {
        Some(wire_payload::Body::ServerHello(hello)) => Ok(hello),
        Some(wire_payload::Body::ErrorFrame(err)) => Err(TransportError::from_error_frame(&err)),
        Some(wire_payload::Body::ForceLogout(logout)) => {
            let code = CoreErrorCode::from_proto_i32(logout.code);
            Err(TransportError::new(code, logout.reason).with_retryable(false))
        }
        _ => Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "first QUIC server frame was not ServerHello",
        )),
    }
}

async fn await_1rtt_connect(
    connecting: quinn::Connecting,
    connect_timeout: Duration,
) -> Result<quinn::Connection, TransportError> {
    timeout(connect_timeout, connecting)
        .await
        .map_err(|_| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                "QUIC handshake timed out",
            )
        })?
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::ServiceUnavailable,
                format!("QUIC handshake failed: {err}"),
            )
        })
}
