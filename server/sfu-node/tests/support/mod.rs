//! Shared UDP and control-plane fixtures for `chat-sfu-node` integration tests.
#![allow(dead_code)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value, json};
use tokio::net::UdpSocket;
use tokio::time::timeout;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::security::{CallJoinTokenClaims, Ed25519JwtCodec};
use chat_sfu_node::backend::{
    SfuControlAction, SfuControlEnvelope, SfuError, SfuEventKind, SfuMediaBackend,
    SfuRouterBackend, SfuRouterOptions,
};
use chat_sfu_node::router::RFC8285_ONE_BYTE_PROFILE;
use chat_sfu_node::token::SfuTokenVerifier;

pub(crate) const TEST_SEED: [u8; 32] = [0x7A_u8; 32];

pub(crate) fn make_backend(
    now: i64,
    worker_count: usize,
) -> Option<(SfuRouterBackend, Arc<FixedClock>)> {
    let codec = Ed25519JwtCodec::from_seed(TEST_SEED, "chat-gateway", "chat-sfu");
    let verifier = SfuTokenVerifier::from_ed25519_public_bytes(
        codec.public_key_bytes(),
        "chat-gateway",
        "chat-sfu",
    );
    let ts = DateTime::<Utc>::from_timestamp(now, 0)?;
    let clock = Arc::new(FixedClock::new(ts));
    let mut opts = SfuRouterOptions::ephemeral_for_tests();
    opts.worker_count = worker_count;
    let backend = SfuRouterBackend::with_options(opts, verifier, clock.clone()).ok()?;
    Some((backend, clock))
}

pub(crate) fn sign_join_token(
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    now: i64,
) -> Option<String> {
    let mut pkcs8 = [
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0,
    ];
    if let Some(slot) = pkcs8.get_mut(16..) {
        slot.copy_from_slice(&TEST_SEED);
    }
    let claims = CallJoinTokenClaims {
        room_id: room_id.to_owned(),
        sub: user_id,
        did: device_id,
        can_publish: true,
        can_screen_share: true,
        iat: now,
        exp: now + 300,
        iss: "chat-gateway".to_owned(),
        aud: "chat-sfu".to_owned(),
    };
    jsonwebtoken::encode(
        &Header::new(Algorithm::EdDSA),
        &claims,
        &EncodingKey::from_ed_der(&pkcs8),
    )
    .ok()
}

pub(crate) async fn join_peer(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    now: i64,
) -> Result<Vec<SfuEventKind>, SfuError> {
    let token = sign_join_token(room_id, user_id, device_id, now).ok_or(SfuError::Internal {
        message: "sign join token".to_owned(),
    })?;
    let json_params = serde_json::to_vec(&json!({ "call_join_token": token })).map_err(|err| {
        SfuError::Internal {
            message: err.to_string(),
        }
    })?;
    let out = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::Join,
            json_params,
        })
        .await?;
    Ok(out.events.into_iter().map(|e| e.kind).collect())
}

pub(crate) async fn bind_loopback_udp() -> Result<UdpSocket, std::io::Error> {
    UdpSocket::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).await
}

pub(crate) fn parse_uuid_field(raw: &[u8], key: &str) -> Result<Uuid, SfuError> {
    let parsed: Value = serde_json::from_slice(raw).map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })?;
    let text = parsed
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| SfuError::Internal {
            message: format!("missing {key}"),
        })?;
    Uuid::parse_str(text).map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })
}

pub(crate) async fn create_and_connect_udp_transport(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    direction: &str,
    remote_addr: Option<SocketAddr>,
) -> Result<(Uuid, SocketAddr), SfuError> {
    let params = serde_json::to_vec(&json!({ "direction": direction })).map_err(|err| {
        SfuError::Internal {
            message: err.to_string(),
        }
    })?;
    let created = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::CreateTransport,
            json_params: params,
        })
        .await?;
    let val: Value =
        serde_json::from_slice(&created.json_result).map_err(|err| SfuError::Internal {
            message: err.to_string(),
        })?;
    let tid = parse_uuid_field(&created.json_result, "transport_id")?;
    let port_u64 = val
        .get("local_port")
        .and_then(Value::as_u64)
        .ok_or_else(|| SfuError::Internal {
            message: "missing local_port".to_owned(),
        })?;
    let port = u16::try_from(port_u64).map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })?;
    let ip: IpAddr = val
        .get("local_ip")
        .and_then(Value::as_str)
        .ok_or_else(|| SfuError::Internal {
            message: "missing local_ip".to_owned(),
        })?
        .parse()
        .map_err(|_| SfuError::Internal {
            message: "invalid ip".to_owned(),
        })?;
    let local_addr = SocketAddr::new(ip, port);

    let connect_json = match remote_addr {
        Some(addr) => json!({ "transport_id": tid, "remote_addr": addr.to_string() }),
        None => json!({ "transport_id": tid }),
    };
    let connect_params = serde_json::to_vec(&connect_json).map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })?;
    backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::ConnectTransport,
            json_params: connect_params,
        })
        .await?;
    Ok((tid, local_addr))
}

pub(crate) async fn produce_video(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    transport_id: Uuid,
    ssrc: u32,
) -> Result<(Uuid, Vec<SfuEventKind>), SfuError> {
    let params = serde_json::to_vec(&json!({
        "transport_id": transport_id,
        "kind": "video",
        "ssrc": ssrc,
        "source_kind": "camera"
    }))
    .map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })?;
    let out = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::Produce,
            json_params: params,
        })
        .await?;
    let pid = parse_uuid_field(&out.json_result, "producer_id")?;
    let kinds = out.events.into_iter().map(|e| e.kind).collect();
    Ok((pid, kinds))
}

pub(crate) async fn consume_stream(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    transport_id: Uuid,
    producer_id: Uuid,
) -> Result<Uuid, SfuError> {
    let params = serde_json::to_vec(&json!({
        "transport_id": transport_id,
        "producer_id": producer_id
    }))
    .map_err(|err| SfuError::Internal {
        message: err.to_string(),
    })?;
    let out = backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action: SfuControlAction::Consume,
            json_params: params,
        })
        .await?;
    parse_uuid_field(&out.json_result, "consumer_id")
}

pub(crate) fn build_srtp_packet(
    ssrc: u32,
    seq: u16,
    audio_dbov: u8,
    spatial: u8,
    temporal: u8,
    opaque_srtp_payload: &[u8],
) -> Vec<u8> {
    let mut pkt = Vec::new();
    pkt.push(0x91);
    pkt.push(0xE0);
    pkt.extend_from_slice(&seq.to_be_bytes());
    pkt.extend_from_slice(&48_000_u32.to_be_bytes());
    pkt.extend_from_slice(&ssrc.to_be_bytes());
    pkt.extend_from_slice(&0x1020_3040_u32.to_be_bytes());

    pkt.extend_from_slice(&RFC8285_ONE_BYTE_PROFILE.to_be_bytes());
    pkt.extend_from_slice(&2_u16.to_be_bytes());
    pkt.extend_from_slice(&[
        0x10,
        0x80 | (audio_dbov & 0x7F),
        0x22,
        0xE0 | (temporal & 0x07),
        spatial & 0x07,
        0x11,
        0x00,
        0x00,
    ]);
    pkt.extend_from_slice(opaque_srtp_payload);
    pkt
}

pub(crate) async fn recv_udp_packet(sock: &UdpSocket) -> Option<Vec<u8>> {
    let mut buf = [0_u8; 2_048];
    match timeout(Duration::from_millis(250), sock.recv_from(&mut buf)).await {
        Ok(Ok((len, _))) => buf.get(..len).map(<[u8]>::to_vec),
        _ => None,
    }
}

pub(crate) async fn set_consumer_pause(
    backend: &SfuRouterBackend,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    consumer_id: Uuid,
    pause: bool,
) -> Result<(), SfuError> {
    let action = if pause {
        SfuControlAction::PauseConsumer
    } else {
        SfuControlAction::ResumeConsumer
    };
    let json_params =
        serde_json::to_vec(&json!({ "consumer_id": consumer_id })).map_err(|err| {
            SfuError::Internal {
                message: err.to_string(),
            }
        })?;
    backend
        .handle_control(SfuControlEnvelope {
            room_id: room_id.to_owned(),
            user_id,
            device_id,
            action,
            json_params,
        })
        .await?;
    Ok(())
}

pub(crate) async fn bind_and_consume(
    backend: &SfuRouterBackend,
    room_id: &str,
    producer_id: Uuid,
    now: i64,
) -> Result<(Uuid, Uuid, Uuid, UdpSocket), Box<dyn std::error::Error>> {
    let (uid, did) = (Uuid::now_v7(), Uuid::now_v7());
    join_peer(backend, room_id, uid, did, now).await?;
    let sock = bind_loopback_udp().await?;
    let (tid, _) = create_and_connect_udp_transport(
        backend,
        room_id,
        uid,
        did,
        "recv",
        Some(sock.local_addr()?),
    )
    .await?;
    let cid = consume_stream(backend, room_id, uid, did, tid, producer_id).await?;
    Ok((uid, did, cid, sock))
}
