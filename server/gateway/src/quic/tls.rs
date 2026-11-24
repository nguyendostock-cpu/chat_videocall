//! `rustls` (ring provider) TLS configuration & pure-Rust Ed25519 self-signed DER generator for QUIC.

use std::sync::Arc;
use std::time::Duration;

use ed25519_dalek::{Signer as _, SigningKey};
use quinn::crypto::rustls::QuicServerConfig;
use ring::rand::{SecureRandom as _, SystemRandom};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use zeroize::Zeroize as _;

use chat_common::config::QuicConfig;
use chat_common::error::AppError;

const ED25519_PKCS8_V1_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// Builds a `quinn::ServerConfig` with `rustls` (`ring` provider), configured ALPN (`"chat-v1-quic"`),
/// idle timeout (`330s`), and returns `(server_config, leaf_cert_der)` for client pinning/tests.
pub fn build_quic_server_config(
    cfg: &QuicConfig,
) -> Result<(quinn::ServerConfig, Vec<u8>), AppError> {
    let _ = rustls::crypto::ring::default_provider().install_default();

    let (certs, key) = match (&cfg.tls_cert_pem_path, &cfg.tls_key_pem_path) {
        (Some(cert_path), Some(key_path)) => load_pem_identity(cert_path, key_path.expose())?,
        (None, None) => generate_self_signed_ed25519_identity()?,
        _ => {
            return Err(AppError::InvalidInput {
                message: "QUIC_TLS_CERT_PATH and QUIC_TLS_KEY_PATH must both be set or both unset"
                    .to_owned(),
            });
        }
    };

    let leaf_der =
        certs
            .first()
            .map(|c| c.as_ref().to_vec())
            .ok_or_else(|| AppError::InvalidInput {
                message: "QUIC TLS certificate chain must not be empty".to_owned(),
            })?;

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls_cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| AppError::Internal(Box::new(err)))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|err| AppError::InvalidInput {
            message: format!("invalid QUIC TLS certificate/key pair: {err}"),
        })?;
    tls_cfg.alpn_protocols = vec![cfg.alpn_protocol.as_bytes().to_vec()];
    // RFC 9001 §4.6.1: QUIC allows only 0 (disable 0-RTT early data to eliminate replay) or u32::MAX.
    tls_cfg.max_early_data_size = 0;

    let quic_crypto =
        QuicServerConfig::try_from(tls_cfg).map_err(|err| AppError::Internal(Box::new(err)))?;
    let mut server_cfg = quinn::ServerConfig::with_crypto(Arc::new(quic_crypto));

    let mut transport = quinn::TransportConfig::default();
    let idle = quinn::IdleTimeout::try_from(Duration::from_secs(cfg.idle_timeout_secs))
        .map_err(|err| AppError::Internal(Box::new(err)))?;
    transport.max_idle_timeout(Some(idle));
    transport.keep_alive_interval(Some(Duration::from_secs(30)));
    server_cfg.transport_config(Arc::new(transport));

    Ok((server_cfg, leaf_der))
}

fn load_pem_identity(
    cert_path: &str,
    key_path: &str,
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), AppError> {
    let cert_iter =
        CertificateDer::pem_file_iter(cert_path).map_err(|err| AppError::InvalidInput {
            message: format!("failed to open QUIC TLS cert PEM '{cert_path}': {err}"),
        })?;
    let mut certs = Vec::new();
    for item in cert_iter {
        certs.push(item.map_err(|err| AppError::InvalidInput {
            message: format!("failed to parse QUIC TLS cert PEM: {err}"),
        })?);
    }
    let key = PrivateKeyDer::from_pem_file(key_path).map_err(|err| AppError::InvalidInput {
        message: format!("failed to parse QUIC TLS key PEM: {err}"),
    })?;
    Ok((certs, key))
}

/// Generates an ephemeral self-signed Ed25519 X.509 v3 DER cert (`CN=localhost`, SAN `localhost` +
/// `127.0.0.1`) for dev and loopback test runs when no production PEM paths are configured.
pub fn generate_self_signed_ed25519_identity()
-> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), AppError> {
    let mut seed = [0_u8; 32];
    SystemRandom::new()
        .fill(&mut seed)
        .map_err(|_| AppError::ExternalUnavailable {
            service: "os_csprng",
        })?;

    let signing_key = SigningKey::from_bytes(&seed);
    let pub_bytes = signing_key.verifying_key().to_bytes();

    let mut pkcs8 = [0_u8; 48];
    pkcs8[..16].copy_from_slice(&ED25519_PKCS8_V1_PREFIX);
    pkcs8[16..].copy_from_slice(&seed);
    seed.zeroize();
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8.to_vec()));
    pkcs8.zeroize();

    let tbs = build_self_signed_tbs_cert(&pub_bytes);
    let signature = signing_key.sign(&tbs).to_bytes();
    let alg_id = der_ed25519_alg_id();

    let mut cert_body = Vec::with_capacity(tbs.len() + alg_id.len() + 72);
    cert_body.extend_from_slice(&tbs);
    cert_body.extend_from_slice(&alg_id);
    cert_body.extend_from_slice(&der_bit_string(&signature));
    let cert_der = der_tlv(0x30, &cert_body);

    Ok((vec![CertificateDer::from(cert_der)], key_der))
}

fn build_self_signed_tbs_cert(ed25519_pub: &[u8; 32]) -> Vec<u8> {
    let version = der_tlv(0xA0, &der_tlv(0x02, &[0x02])); // v3
    let serial = der_tlv(0x02, &[0x01]);
    let alg_id = der_ed25519_alg_id();
    let cn_oid = der_tlv(0x06, &[0x55, 0x04, 0x03]); // 2.5.4.3 CN
    let cn_val = der_tlv(0x0C, b"localhost");
    let rdn_attr = der_tlv(0x30, &[cn_oid, cn_val].concat());
    let name = der_tlv(0x30, &der_tlv(0x31, &rdn_attr));

    // Validity: 2024-01-01T00:00:00Z .. 2035-12-31T23:59:59Z (UTCTime)
    let not_before = der_tlv(0x17, b"240101000000Z");
    let not_after = der_tlv(0x17, b"351231235959Z");
    let validity = der_tlv(0x30, &[not_before, not_after].concat());

    let spki = der_tlv(
        0x30,
        &[alg_id.clone(), der_bit_string(ed25519_pub)].concat(),
    );

    // SubjectAlternativeName: DNS:localhost + IP:127.0.0.1
    let dns_name = der_tlv(0x82, b"localhost");
    let ip_v4 = der_tlv(0x87, &[127, 0, 0, 1]);
    let san_seq = der_tlv(0x30, &[dns_name, ip_v4].concat());
    let san_oid = der_tlv(0x06, &[0x55, 0x1D, 0x11]); // 2.5.29.17
    let san_ext = der_tlv(0x30, &[san_oid, der_tlv(0x04, &san_seq)].concat());
    let extensions = der_tlv(0xA3, &der_tlv(0x30, &san_ext));

    let tbs_inner = [
        version,
        serial,
        alg_id,
        name.clone(),
        validity,
        name,
        spki,
        extensions,
    ]
    .concat();
    der_tlv(0x30, &tbs_inner)
}

fn der_ed25519_alg_id() -> Vec<u8> {
    // OID 1.3.101.112 (id-Ed25519)
    der_tlv(0x30, &der_tlv(0x06, &[0x2B, 0x65, 0x70]))
}

fn der_bit_string(bytes: &[u8]) -> Vec<u8> {
    let mut content = Vec::with_capacity(1 + bytes.len());
    content.push(0x00); // 0 unused bits
    content.extend_from_slice(bytes);
    der_tlv(0x03, &content)
}

fn der_tlv(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + value.len());
    out.push(tag);
    let len = value.len();
    if len < 0x80 {
        out.push(u8::try_from(len).unwrap_or(0));
    } else if len <= 0xFF {
        out.push(0x81);
        out.push(u8::try_from(len).unwrap_or(0));
    } else {
        out.push(0x82);
        let len_u16 = u16::try_from(len).unwrap_or(u16::MAX);
        out.extend_from_slice(&len_u16.to_be_bytes());
    }
    out.extend_from_slice(value);
    out
}
