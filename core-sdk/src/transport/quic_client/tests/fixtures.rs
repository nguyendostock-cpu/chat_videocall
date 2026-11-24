//! Pure-Rust ephemeral Ed25519 X.509 v3 DER certificate chain & loopback `quinn` QUIC test server.

use std::net::SocketAddr;
use std::sync::Arc;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chrono::Utc;
use ed25519_dalek::{Signer as _, SigningKey};
use rand::Rng as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

use crate::transport::ws_client::{decode_envelope_async, encode_envelope_async};

use super::super::framing::{QUIC_ALPN_PROTOCOL, read_framed_envelope, write_framed_envelope};

pub(super) struct TestQuicCertBundle {
    pub(super) ca_cert_der: Vec<u8>,
    pub(super) server_cert_chain: Vec<CertificateDer<'static>>,
    pub(super) server_key_der: PrivateKeyDer<'static>,
}

/// Generates an ephemeral RFC 5280 Ed25519 CA + `localhost` server leaf certificate chain.
pub(super) fn generate_localhost_cert_bundle() -> TestQuicCertBundle {
    let mut rng = rand::rng();
    let mut ca_seed = [0_u8; 32];
    let mut leaf_seed = [0_u8; 32];
    rng.fill_bytes(&mut ca_seed);
    rng.fill_bytes(&mut leaf_seed);

    let ca_key = SigningKey::from_bytes(&ca_seed);
    let leaf_key = SigningKey::from_bytes(&leaf_seed);

    let ca_der = build_ed25519_x509_cert(
        1,
        "chat-quic-test-ca",
        "chat-quic-test-ca",
        &ca_key.verifying_key().to_bytes(),
        &ca_key,
        true,
        None,
    );
    let leaf_der = build_ed25519_x509_cert(
        2,
        "chat-quic-test-ca",
        "localhost",
        &leaf_key.verifying_key().to_bytes(),
        &ca_key,
        false,
        Some("localhost"),
    );

    let pkcs8 = encode_ed25519_pkcs8(&leaf_seed);
    TestQuicCertBundle {
        ca_cert_der: ca_der.clone(),
        server_cert_chain: vec![CertificateDer::from(leaf_der), CertificateDer::from(ca_der)],
        server_key_der: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8)),
    }
}

/// Spawns a loopback `quinn` QUIC server handling `ClientHello` -> `ServerHello`, `Ping`, and `SendMessageRequest`.
pub(super) fn spawn_mock_quic_server(
    bundle: &TestQuicCertBundle,
) -> (SocketAddr, quinn::Endpoint, tokio::task::JoinHandle<()>) {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls_srv = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("tls13 server")
        .with_no_client_auth()
        .with_single_cert(
            bundle.server_cert_chain.clone(),
            bundle.server_key_der.clone_key(),
        )
        .expect("single cert");
    tls_srv.alpn_protocols = vec![QUIC_ALPN_PROTOCOL.as_bytes().to_vec()];
    tls_srv.max_early_data_size = u32::MAX;

    let quic_crypto =
        quinn::crypto::rustls::QuicServerConfig::try_from(Arc::new(tls_srv)).expect("quic srv cfg");
    let srv_cfg = quinn::ServerConfig::with_crypto(Arc::new(quic_crypto));
    let endpoint =
        quinn::Endpoint::server(srv_cfg, "127.0.0.1:0".parse().expect("addr")).expect("bind quic");
    let addr = endpoint.local_addr().expect("local addr");

    let srv_ep = endpoint.clone();
    let task = tokio::spawn(async move {
        while let Some(incoming) = srv_ep.accept().await {
            tokio::spawn(async move {
                let Ok(conn) = incoming.await else {
                    return;
                };
                let Ok((mut send, mut recv)) = conn.accept_bi().await else {
                    return;
                };
                serve_quic_stream(&mut send, &mut recv).await;
            });
        }
    });
    (addr, endpoint, task)
}

async fn serve_quic_stream(send: &mut quinn::SendStream, recv: &mut quinn::RecvStream) {
    let Ok(hello_raw) = read_framed_envelope(recv).await else {
        return;
    };
    let Ok(hello_dec) = decode_envelope_async(hello_raw).await else {
        return;
    };
    let server_hello = proto::WirePayload {
        body: Some(wire_payload::Body::ServerHello(proto::ServerHello {
            negotiated_version: 1,
            server_time_ms: Utc::now().timestamp_millis(),
            heartbeat_interval_secs: 45,
            max_text_bytes: 16_384,
            max_ws_frame_bytes: 262_144,
            server_ttl_days: 14,
        })),
    };
    if let Ok(wire) = encode_envelope_async(
        hello_dec.correlation_id,
        Utc::now().timestamp_millis(),
        server_hello,
        false,
    )
    .await
    {
        let _ = write_framed_envelope(send, &wire).await;
    }

    while let Ok(raw) = read_framed_envelope(recv).await {
        let Ok(dec) = decode_envelope_async(raw).await else {
            break;
        };
        let Some(body) = build_mock_quic_reply(dec.payload.body) else {
            continue;
        };
        if let Ok(wire) = encode_envelope_async(
            dec.correlation_id,
            Utc::now().timestamp_millis(),
            proto::WirePayload { body: Some(body) },
            false,
        )
        .await
        {
            let _ = write_framed_envelope(send, &wire).await;
        }
    }
}

fn build_mock_quic_reply(body: Option<wire_payload::Body>) -> Option<wire_payload::Body> {
    match body {
        Some(wire_payload::Body::Ping(p)) => Some(wire_payload::Body::Pong(proto::Pong {
            seq: p.seq,
            server_time_ms: Utc::now().timestamp_millis(),
        })),
        Some(wire_payload::Body::SendMessageRequest(req)) => {
            Some(wire_payload::Body::SendMessageAck(proto::SendMessageAck {
                conversation_id: req.conversation_id,
                client_msg_id: req.client_msg_id,
                server_msg_id: "srv-quic-1".to_owned(),
                timeline_epoch: 1,
                seq_id: 1,
                created_at_ms: Utc::now().timestamp_millis(),
                is_duplicate: false,
            }))
        }
        _ => None,
    }
}

fn encode_ed25519_pkcs8(seed: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(48);
    out.extend_from_slice(&[
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ]);
    out.extend_from_slice(seed);
    out
}

fn build_ed25519_x509_cert(
    serial: u8,
    issuer_cn: &str,
    subject_cn: &str,
    subject_pub: &[u8; 32],
    signer: &SigningKey,
    is_ca: bool,
    dns_san: Option<&str>,
) -> Vec<u8> {
    let alg_id = der_tlv(0x30, &[0x06, 0x03, 0x2b, 0x65, 0x70]);
    let version = der_tlv(0xa0, &[0x02, 0x01, 0x02]);
    let serial_tlv = der_tlv(0x02, &[serial]);
    let issuer = der_cn_name(issuer_cn);
    let subject = der_cn_name(subject_cn);

    let mut validity_body = Vec::new();
    validity_body.extend_from_slice(&der_tlv(0x17, b"200101000000Z"));
    validity_body.extend_from_slice(&der_tlv(0x18, b"20991231235959Z"));
    let validity = der_tlv(0x30, &validity_body);

    let mut spki_body = alg_id.clone();
    spki_body.extend_from_slice(&der_bit_string(subject_pub));
    let spki = der_tlv(0x30, &spki_body);

    let exts = build_extensions(is_ca, dns_san);

    let mut tbs_body = Vec::new();
    tbs_body.extend_from_slice(&version);
    tbs_body.extend_from_slice(&serial_tlv);
    tbs_body.extend_from_slice(&alg_id);
    tbs_body.extend_from_slice(&issuer);
    tbs_body.extend_from_slice(&validity);
    tbs_body.extend_from_slice(&subject);
    tbs_body.extend_from_slice(&spki);
    tbs_body.extend_from_slice(&exts);
    let tbs = der_tlv(0x30, &tbs_body);

    let sig = signer.sign(&tbs);
    let mut cert_body = tbs;
    cert_body.extend_from_slice(&alg_id);
    cert_body.extend_from_slice(&der_bit_string(&sig.to_bytes()));
    der_tlv(0x30, &cert_body)
}

fn build_extensions(is_ca: bool, dns_san: Option<&str>) -> Vec<u8> {
    let mut seq = Vec::new();
    let bc_val = if is_ca {
        der_tlv(0x30, &[0x01, 0x01, 0xff])
    } else {
        der_tlv(0x30, &[])
    };
    seq.extend_from_slice(&der_extension(&[0x55, 0x1d, 0x13], true, &bc_val));

    let ku_val = if is_ca {
        vec![0x03, 0x02, 0x02, 0x84] // digitalSignature + keyCertSign
    } else {
        vec![0x03, 0x02, 0x07, 0x80] // digitalSignature
    };
    seq.extend_from_slice(&der_extension(&[0x55, 0x1d, 0x0f], true, &ku_val));

    if !is_ca {
        let server_auth_oid = der_tlv(0x06, &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01]);
        let eku = der_tlv(0x30, &server_auth_oid);
        seq.extend_from_slice(&der_extension(&[0x55, 0x1d, 0x25], false, &eku));
    }

    if let Some(dns) = dns_san {
        let san_entry = der_tlv(0x82, dns.as_bytes());
        let san = der_tlv(0x30, &san_entry);
        seq.extend_from_slice(&der_extension(&[0x55, 0x1d, 0x11], false, &san));
    }

    der_tlv(0xa3, &der_tlv(0x30, &seq))
}

fn der_extension(oid_bytes: &[u8], critical: bool, value_der: &[u8]) -> Vec<u8> {
    let mut body = der_tlv(0x06, oid_bytes);
    if critical {
        body.extend_from_slice(&[0x01, 0x01, 0xff]);
    }
    body.extend_from_slice(&der_tlv(0x04, value_der));
    der_tlv(0x30, &body)
}

fn der_cn_name(cn: &str) -> Vec<u8> {
    let mut atv = der_tlv(0x06, &[0x55, 0x04, 0x03]);
    atv.extend_from_slice(&der_tlv(0x0c, cn.as_bytes()));
    der_tlv(0x30, &der_tlv(0x31, &der_tlv(0x30, &atv)))
}

fn der_bit_string(bytes: &[u8]) -> Vec<u8> {
    let mut content = Vec::with_capacity(bytes.len() + 1);
    content.push(0x00);
    content.extend_from_slice(bytes);
    der_tlv(0x03, &content)
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 5);
    out.push(tag);
    let len = content.len();
    if len < 0x80 {
        out.push(u8::try_from(len).expect("len < 128"));
    } else if len <= 0xff {
        out.push(0x81);
        out.push(u8::try_from(len).expect("len <= 255"));
    } else {
        out.push(0x82);
        let len_u16 = u16::try_from(len).expect("len <= 65535");
        out.extend_from_slice(&len_u16.to_be_bytes());
    }
    out.extend_from_slice(content);
    out
}
