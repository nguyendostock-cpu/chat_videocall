//! LAN TCP sender side (`LanTransferSender`) serving resumable `64 KiB` AEAD chunks
//! after `X25519`/`HKDF`/SAS pairing handshake (`US-032` AC#3).

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use crate::storage::DbConnectionFactory;

use super::BackupTransferError;
use super::archive::extract_snapshot;
use super::lan_crypto::{
    EphemeralKeyPair, LanSessionKeys, QrPairingPayload, validate_lan_session_id,
};
use super::lan_wire::{
    IO_TIMEOUT, LAN_SAS_PROBE_SENTINEL, MSG_CHUNK_ACK, MSG_CHUNK_DATA, MSG_COMPLETE, decode_u32_le,
    read_client_hello, read_frame, write_frame, write_server_hello,
};

/// Probes the active outbound LAN IPv4 address using a non-transmitting stdlib UDP route lookup,
/// falling back to `127.0.0.1` when offline or when no RFC1918/link-local interface is active.
#[must_use]
pub fn detect_local_lan_ipv4() -> Ipv4Addr {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
        return Ipv4Addr::LOCALHOST;
    };
    if sock.connect("192.0.2.1:80").is_err() {
        return Ipv4Addr::LOCALHOST;
    }
    match sock.local_addr().map(|addr| addr.ip()) {
        Ok(IpAddr::V4(v4)) if v4.is_private() || v4.is_link_local() => v4,
        _ => Ipv4Addr::LOCALHOST,
    }
}

/// Outcome of a sender-side LAN connection session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanSendOutcome {
    pub sas_code: String,
    pub resumed_from_chunk: u32,
    pub chunks_sent: u32,
    pub completed: bool,
}

/// Listening LAN sender bound to a local TCP port, holding the snapshot prepared for transfer.
#[derive(Debug)]
pub struct LanTransferSender {
    listener: TcpListener,
    local_addr: SocketAddr,
    keypair: EphemeralKeyPair,
    session_nonce: [u8; 16],
    qr_payload: QrPairingPayload,
    chunk_size: usize,
    plaintext_archive: Vec<u8>,
}

impl LanTransferSender {
    /// Extracts a snapshot from `db_factory`, binds a LAN TCP listener on `bind_addr`,
    /// and prepares the QR pairing payload for Device B.
    pub async fn bind_and_prepare(
        db_factory: &DbConnectionFactory,
        bind_addr: &str,
        chunk_size_bytes: usize,
        now_ms: i64,
    ) -> Result<Self, BackupTransferError> {
        let chunk_size = chunk_size_bytes.clamp(4096, 1024 * 1024);
        let reader = db_factory.open_reader()?;
        let snapshot = extract_snapshot(&reader, now_ms)?;
        drop(reader);

        let plaintext_archive = serde_json::to_vec(&snapshot)
            .map_err(|err| BackupTransferError::Serialization(err.to_string()))?;
        let archive_sha256_hex = hex::encode(Sha256::digest(&plaintext_archive));
        let total_chunks = u32::try_from(plaintext_archive.len().div_ceil(chunk_size).max(1))
            .map_err(|_| BackupTransferError::InvalidInput("too many LAN chunks".to_owned()))?;

        let listener = TcpListener::bind(bind_addr).await?;
        let local_addr = listener.local_addr()?;
        let advertised_addr = if local_addr.ip().is_unspecified() {
            SocketAddr::new(IpAddr::V4(detect_local_lan_ipv4()), local_addr.port())
        } else {
            local_addr
        };
        let keypair = EphemeralKeyPair::generate()?;
        let (session_id, session_nonce) = generate_session_identity()?;

        let qr_payload = QrPairingPayload {
            version: 1,
            session_id,
            lan_addr: advertised_addr.to_string(),
            sender_x25519_pub_hex: hex::encode(keypair.public_bytes()),
            session_nonce_hex: hex::encode(session_nonce),
            chunk_size_bytes: u32::try_from(chunk_size).unwrap_or(65_536),
            total_chunks,
            total_bytes: u64::try_from(plaintext_archive.len()).unwrap_or(0),
            archive_sha256_hex,
        };
        qr_payload.validate()?;

        Ok(Self {
            listener,
            local_addr,
            keypair,
            session_nonce,
            qr_payload,
            chunk_size,
            plaintext_archive,
        })
    }

    /// Returns the QR pairing payload to encode as a QR code on Device A.
    #[must_use]
    pub const fn qr_payload(&self) -> &QrPairingPayload {
        &self.qr_payload
    }

    /// Returns the bound local TCP socket address.
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Accepts one incoming receiver connection, performs `X25519`/`HKDF`/SAS handshake,
    /// and streams encrypted chunks starting from the peer's requested `resume_from_chunk`.
    pub async fn serve_next_connection(&self) -> Result<LanSendOutcome, BackupTransferError> {
        let (mut stream, _) =
            timeout(IO_TIMEOUT, self.listener.accept())
                .await
                .map_err(|_| {
                    BackupTransferError::Interrupted("sender accept timed out".to_owned())
                })??;

        let (peer_pub, req_sid, resume_from) = read_client_hello(&mut stream).await?;
        validate_lan_session_id(&req_sid)?;
        if req_sid != self.qr_payload.session_id {
            return Err(BackupTransferError::AuthenticationFailed(
                "LAN session_id mismatch".to_owned(),
            ));
        }
        let is_sas_probe = resume_from == LAN_SAS_PROBE_SENTINEL;
        if !is_sas_probe && resume_from > self.qr_payload.total_chunks {
            return Err(BackupTransferError::InvalidInput(
                "resume_from_chunk exceeds total_chunks".to_owned(),
            ));
        }

        let shared = self.keypair.diffie_hellman(&peer_pub)?;
        let keys = LanSessionKeys::derive(
            shared,
            &self.qr_payload.session_id,
            &self.session_nonce,
            self.keypair.public_bytes(),
            &peer_pub,
        )?;
        write_server_hello(
            &mut stream,
            keys.sas_code(),
            self.qr_payload.total_chunks,
            resume_from,
        )
        .await?;

        if is_sas_probe {
            return Ok(LanSendOutcome {
                sas_code: keys.sas_code().to_owned(),
                resumed_from_chunk: LAN_SAS_PROBE_SENTINEL,
                chunks_sent: 0,
                completed: false,
            });
        }

        self.stream_chunks_from(&mut stream, &keys, resume_from)
            .await
    }

    async fn stream_chunks_from(
        &self,
        stream: &mut TcpStream,
        keys: &LanSessionKeys,
        resume_from: u32,
    ) -> Result<LanSendOutcome, BackupTransferError> {
        let mut chunks_sent = 0_u32;
        for chunk_idx in resume_from..self.qr_payload.total_chunks {
            let start = usize::try_from(chunk_idx).unwrap_or(0) * self.chunk_size;
            let end = (start + self.chunk_size).min(self.plaintext_archive.len());
            let plain = self.plaintext_archive.get(start..end).unwrap_or(&[]);
            let sealed = keys.seal_chunk(
                &self.qr_payload.session_id,
                chunk_idx,
                self.qr_payload.total_chunks,
                plain,
            )?;

            let mut frame = Vec::with_capacity(4 + sealed.len());
            frame.extend_from_slice(&chunk_idx.to_le_bytes());
            frame.extend_from_slice(&sealed);
            if write_frame(stream, MSG_CHUNK_DATA, &frame).await.is_err() {
                return Ok(LanSendOutcome {
                    sas_code: keys.sas_code().to_owned(),
                    resumed_from_chunk: resume_from,
                    chunks_sent,
                    completed: false,
                });
            }

            let Ok((ack_type, ack_payload)) = read_frame(stream).await else {
                return Ok(LanSendOutcome {
                    sas_code: keys.sas_code().to_owned(),
                    resumed_from_chunk: resume_from,
                    chunks_sent,
                    completed: false,
                });
            };
            if ack_type != MSG_CHUNK_ACK || decode_u32_le(&ack_payload)? != chunk_idx {
                return Err(BackupTransferError::Interrupted(
                    "unexpected chunk ack from receiver".to_owned(),
                ));
            }
            chunks_sent = chunks_sent.saturating_add(1);
        }

        let completed = matches!(read_frame(stream).await, Ok((MSG_COMPLETE, _)));
        Ok(LanSendOutcome {
            sas_code: keys.sas_code().to_owned(),
            resumed_from_chunk: resume_from,
            chunks_sent,
            completed,
        })
    }
}

fn generate_session_identity() -> Result<(String, [u8; 16]), BackupTransferError> {
    let rng = SystemRandom::new();
    let mut session_nonce = [0_u8; 16];
    let mut sid_bytes = [0_u8; 12];
    rng.fill(&mut session_nonce)
        .map_err(|_| BackupTransferError::AuthenticationFailed("CSPRNG nonce failed".to_owned()))?;
    rng.fill(&mut sid_bytes)
        .map_err(|_| BackupTransferError::AuthenticationFailed("CSPRNG sid failed".to_owned()))?;
    Ok((format!("lan-{}", hex::encode(sid_bytes)), session_nonce))
}
