//! Unit tests for QUIC `quinn` listener, length-prefixed framing, ALPN, and 0-RTT anti-replay (`US-045`).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use chrono::{TimeZone as _, Utc};
use rustls::pki_types::CertificateDer;
use tokio::sync::watch;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::QuicConfig;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::codec::{CURRENT_PROTOCOL_VERSION, decode_envelope_async, encode_envelope_async};
use crate::ws::hub::WsHub;
use crate::ws::session::{
    AllowAllRevocationChecker, CAPABILITY_E2EE_V1, CAPABILITY_QUIC_WEBTRANSPORT,
    CAPABILITY_SMART_HEARTBEAT, NoopCommandDispatcher, WsSessionDeps,
};

use super::{
    QuicListener, is_zero_rtt_safe_payload, read_framed_envelope, verify_zero_rtt_frame_safe,
    write_framed_envelope,
};

const NOW_UNIX: i64 = 1_760_000_000;

fn build_client_endpoint(cert_der: &[u8], alpn: &str) -> quinn::Endpoint {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(cert_der.to_vec())).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![alpn.as_bytes().to_vec()];
    let quic_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
    let mut endpoint =
        quinn::Endpoint::client(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
    endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(quic_crypto)));
    endpoint
}

#[tokio::test]
async fn quic_listener_accepts_client_hello_capabilities_and_ping_pong() {
    let now = Utc.timestamp_opt(NOW_UNIX, 0).unwrap();
    let clock = Arc::new(FixedClock::new(now));
    let codec = Arc::new(Ed25519JwtCodec::from_seed([0x63; 32], "gw", "client"));
    let user_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let token = codec
        .issue_access_token(user_id, device_id, 1, NOW_UNIX, ACCESS_TOKEN_TTL_SECS)
        .unwrap()
        .expose()
        .clone();

    let deps = Arc::new(WsSessionDeps::new(
        Arc::new(WsHub::with_defaults()),
        codec,
        Arc::new(AllowAllRevocationChecker),
        Arc::new(NoopCommandDispatcher),
        clock,
        None,
    ));
    let cfg = QuicConfig {
        enabled: true,
        listen_addr: "127.0.0.1:0".to_owned(),
        ..QuicConfig::default()
    };
    let listener = QuicListener::bind(&cfg, deps).unwrap();
    let addr = listener.local_addr();
    let cert_der = listener.cert_der().to_vec();
    let active_handle = listener.active_connections_handle();
    let (drain_tx, drain_rx) = watch::channel(false);
    let task = listener.spawn(drain_rx);

    let client_ep = build_client_endpoint(&cert_der, &cfg.alpn_protocol);
    let conn = client_ep.connect(addr, "localhost").unwrap().await.unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    send_hello_and_assert_server_hello(&mut send, &mut recv, token, device_id).await;
    assert_eq!(active_handle.load(Ordering::Acquire), 1);

    let ping = proto::WirePayload {
        body: Some(wire_payload::Body::Ping(proto::Ping { seq: 42 })),
    };
    let ping_wire = encode_envelope_async(2, NOW_UNIX * 1000, ping, false)
        .await
        .unwrap();
    write_framed_envelope(&mut send, &ping_wire).await.unwrap();

    let raw_pong = read_framed_envelope(&mut recv).await.unwrap().unwrap();
    let decoded_pong = decode_envelope_async(raw_pong).await.unwrap();
    assert!(matches!(
        decoded_pong.payload.body,
        Some(wire_payload::Body::Pong(p)) if p.seq == 42
    ));

    conn.close(0u32.into(), b"done");
    let _ = drain_tx.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
}

async fn send_hello_and_assert_server_hello(
    send: &mut quinn::SendStream,
    recv: &mut quinn::RecvStream,
    access_token: String,
    device_id: Uuid,
) {
    let hello = proto::WirePayload {
        body: Some(wire_payload::Body::ClientHello(proto::ClientHello {
            protocol_version: CURRENT_PROTOCOL_VERSION,
            access_token,
            device_id: device_id.to_string(),
            platform: proto::Platform::Linux as i32,
            app_version: "0.4.0".to_owned(),
            supports_zstd: false,
            capabilities: vec![
                CAPABILITY_E2EE_V1.to_owned(),
                CAPABILITY_QUIC_WEBTRANSPORT.to_owned(),
                CAPABILITY_SMART_HEARTBEAT.to_owned(),
            ],
        })),
    };
    let hello_wire = encode_envelope_async(1, NOW_UNIX * 1000, hello, false)
        .await
        .unwrap();
    write_framed_envelope(send, &hello_wire).await.unwrap();
    let raw_server_hello = read_framed_envelope(recv).await.unwrap().unwrap();
    let decoded_hello = decode_envelope_async(raw_server_hello).await.unwrap();
    assert!(matches!(
        decoded_hello.payload.body,
        Some(wire_payload::Body::ServerHello(_))
    ));
}

#[tokio::test]
async fn zero_rtt_anti_replay_guard_blocks_mutating_frames_and_allows_idempotent() {
    let ping = proto::WirePayload {
        body: Some(wire_payload::Body::Ping(proto::Ping { seq: 1 })),
    };
    let send_msg = proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageRequest(
            proto::SendMessageRequest::default(),
        )),
    };
    assert!(is_zero_rtt_safe_payload(&ping));
    assert!(!is_zero_rtt_safe_payload(&send_msg));

    let ping_wire = encode_envelope_async(1, 100, ping, false).await.unwrap();
    assert!(verify_zero_rtt_frame_safe(ping_wire).await.is_ok());

    let msg_wire = encode_envelope_async(2, 100, send_msg, false)
        .await
        .unwrap();
    assert!(verify_zero_rtt_frame_safe(msg_wire).await.is_err());
}
