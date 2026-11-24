//! Pure-Rust TLS 1.3 (`rustls` + `ring`, `0` OpenSSL) and `quinn::ClientConfig` builder (`US-045`).

use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::CertificateDer;

use crate::transport::{CoreErrorCode, TransportError};

/// Default QUIC connection idle timeout (`330 s`, accommodates `300 s` Mars Smart Heartbeat).
pub const DEFAULT_QUIC_IDLE_TIMEOUT_SECS: u64 = 330;

/// Options for building a `quinn::ClientConfig` backed by `rustls` `ring` TLS 1.3.
#[derive(Clone)]
pub(super) struct QuicTlsBuildOpts {
    pub(super) alpn_protocol: String,
    pub(super) enable_zero_rtt: bool,
    pub(super) idle_timeout: Duration,
    pub(super) custom_root_certs_der: Vec<Vec<u8>>,
    pub(super) session_store: Option<Arc<dyn rustls::client::ClientSessionStore>>,
}

/// Constructs a TLS 1.3 `quinn::ClientConfig` using the pure-Rust `ring` `CryptoProvider` (`0` OpenSSL).
///
/// # Security Note (`SEC-G4-L01` — Fail-Closed Root Certificate Policy)
///
/// Under the Phase 4 dependency freeze (`core-sdk/Cargo.toml` locked; `webpki-roots` is not a direct
/// dependency), this builder intentionally initializes `rustls::RootCertStore::empty()` whenever
/// `opts.custom_root_certs_der` is empty and **never** disables TLS certificate verification.
/// Any server presenting a certificate not chained to a configured root CA is rejected *fail-closed*
/// during the TLS 1.3 handshake, allowing `TransportConnector` to fall back cleanly (`<= 2.000 ms`)
/// to WSS backed by `rustls-tls-webpki-roots`.
pub(super) fn build_quinn_client_config(
    opts: &QuicTlsBuildOpts,
) -> Result<quinn::ClientConfig, TransportError> {
    if opts.alpn_protocol.trim().is_empty() {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "QUIC ALPN protocol must not be empty",
        ));
    }

    let mut roots = rustls::RootCertStore::empty();
    for der in &opts.custom_root_certs_der {
        roots
            .add(CertificateDer::from(der.clone()))
            .map_err(|err| {
                TransportError::new(
                    CoreErrorCode::InvalidInput,
                    format!("invalid QUIC root certificate DER: {err}"),
                )
            })?;
    }

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls_config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to configure rustls TLS 1.3 for QUIC: {err}"),
            )
        })?
        .with_root_certificates(roots)
        .with_no_client_auth();

    tls_config.alpn_protocols = vec![opts.alpn_protocol.as_bytes().to_vec()];
    tls_config.enable_early_data = opts.enable_zero_rtt;
    if let Some(store) = &opts.session_store {
        tls_config.resumption = rustls::client::Resumption::store(Arc::clone(store));
    }

    let quic_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(Arc::new(tls_config))
        .map_err(|err| {
            TransportError::new(
                CoreErrorCode::Internal,
                format!("failed to build quinn rustls crypto config: {err}"),
            )
        })?;

    let mut client_config = quinn::ClientConfig::new(Arc::new(quic_crypto));
    let mut transport_cfg = quinn::TransportConfig::default();
    let idle = quinn::IdleTimeout::try_from(opts.idle_timeout).map_err(|err| {
        TransportError::new(
            CoreErrorCode::InvalidInput,
            format!("invalid QUIC idle timeout: {err}"),
        )
    })?;
    transport_cfg.max_idle_timeout(Some(idle));
    client_config.transport_config(Arc::new(transport_cfg));

    Ok(client_config)
}
