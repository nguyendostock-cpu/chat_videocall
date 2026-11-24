//! Framed binary wire codec with bounded frame limits and explicit timeouts for LAN QR transfer.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use super::{BackupTransferError, LAN_TRANSFER_CHUNK_SIZE_BYTES};

pub(super) const IO_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_FRAME_BYTES: usize = LAN_TRANSFER_CHUNK_SIZE_BYTES + 4096;

pub(super) const MSG_CLIENT_HELLO: u8 = 1;
pub(super) const MSG_SERVER_HELLO: u8 = 2;
pub(super) const MSG_CHUNK_DATA: u8 = 3;
pub(super) const MSG_CHUNK_ACK: u8 = 4;
pub(super) const MSG_COMPLETE: u8 = 5;

/// Sentinel `resume_from_chunk` value for a lightweight X25519 SAS pairing probe without chunk I/O.
pub const LAN_SAS_PROBE_SENTINEL: u32 = u32::MAX;

pub(super) async fn write_client_hello(
    stream: &mut TcpStream,
    pub_key: &[u8; 32],
    session_id: &str,
    resume_from: u32,
) -> Result<(), BackupTransferError> {
    let sid_bytes = session_id.as_bytes();
    let sid_len = u16::try_from(sid_bytes.len())
        .map_err(|_| BackupTransferError::InvalidInput("session_id too long".to_owned()))?;
    let mut buf = Vec::with_capacity(32 + 2 + sid_bytes.len() + 4);
    buf.extend_from_slice(pub_key);
    buf.extend_from_slice(&sid_len.to_le_bytes());
    buf.extend_from_slice(sid_bytes);
    buf.extend_from_slice(&resume_from.to_le_bytes());
    write_frame(stream, MSG_CLIENT_HELLO, &buf).await
}

pub(super) async fn read_client_hello(
    stream: &mut TcpStream,
) -> Result<([u8; 32], String, u32), BackupTransferError> {
    let (ty, payload) = read_frame(stream).await?;
    if ty != MSG_CLIENT_HELLO || payload.len() < 38 {
        return Err(BackupTransferError::InvalidInput(
            "invalid CLIENT_HELLO".to_owned(),
        ));
    }
    let mut pub_key = [0_u8; 32];
    if let Some(pk_slice) = payload.get(0..32) {
        pub_key.copy_from_slice(pk_slice);
    }
    let sid_len = usize::from(u16::from_le_bytes([
        *payload.get(32).unwrap_or(&0),
        *payload.get(33).unwrap_or(&0),
    ]));
    if payload.len() != 34 + sid_len + 4 {
        return Err(BackupTransferError::InvalidInput(
            "malformed CLIENT_HELLO length".to_owned(),
        ));
    }
    let sid_slice = payload.get(34..34 + sid_len).unwrap_or(&[]);
    let sid = String::from_utf8(sid_slice.to_vec())
        .map_err(|_| BackupTransferError::InvalidInput("non-UTF8 session_id".to_owned()))?;
    let resume = decode_u32_le(payload.get(34 + sid_len..).unwrap_or(&[]))?;
    Ok((pub_key, sid, resume))
}

pub(super) async fn write_server_hello(
    stream: &mut TcpStream,
    sas_code: &str,
    total_chunks: u32,
    resume_from: u32,
) -> Result<(), BackupTransferError> {
    let mut buf = Vec::with_capacity(15);
    buf.extend_from_slice(sas_code.as_bytes());
    buf.extend_from_slice(&total_chunks.to_le_bytes());
    buf.extend_from_slice(&resume_from.to_le_bytes());
    write_frame(stream, MSG_SERVER_HELLO, &buf).await
}

pub(super) async fn read_server_hello(
    stream: &mut TcpStream,
) -> Result<(String, u32, u32), BackupTransferError> {
    let (ty, payload) = read_frame(stream).await?;
    if ty != MSG_SERVER_HELLO || payload.len() != 15 {
        return Err(BackupTransferError::InvalidInput(
            "invalid SERVER_HELLO".to_owned(),
        ));
    }
    let sas = String::from_utf8(payload.get(0..7).unwrap_or(&[]).to_vec())
        .map_err(|_| BackupTransferError::InvalidInput("invalid SAS encoding".to_owned()))?;
    let total = decode_u32_le(payload.get(7..11).unwrap_or(&[]))?;
    let resume = decode_u32_le(payload.get(11..15).unwrap_or(&[]))?;
    Ok((sas, total, resume))
}

pub(super) async fn write_frame(
    stream: &mut TcpStream,
    msg_type: u8,
    payload: &[u8],
) -> Result<(), BackupTransferError> {
    let len = u32::try_from(payload.len())
        .map_err(|_| BackupTransferError::InvalidInput("LAN frame too large".to_owned()))?;
    let mut hdr = [0_u8; 5];
    hdr[0] = msg_type;
    hdr[1..5].copy_from_slice(&len.to_le_bytes());
    timeout(IO_TIMEOUT, async {
        stream.write_all(&hdr).await?;
        stream.write_all(payload).await?;
        stream.flush().await
    })
    .await
    .map_err(|_| BackupTransferError::Interrupted("LAN write timed out".to_owned()))??;
    Ok(())
}

pub(super) async fn read_frame(
    stream: &mut TcpStream,
) -> Result<(u8, Vec<u8>), BackupTransferError> {
    let mut hdr = [0_u8; 5];
    timeout(IO_TIMEOUT, stream.read_exact(&mut hdr))
        .await
        .map_err(|_| BackupTransferError::Interrupted("LAN read header timed out".to_owned()))??;
    let msg_type = hdr[0];
    let len = usize::try_from(decode_u32_le(&hdr[1..5])?).unwrap_or(0);
    if len > MAX_FRAME_BYTES {
        return Err(BackupTransferError::InvalidInput(
            "LAN frame exceeds max allowed size".to_owned(),
        ));
    }
    let mut payload = vec![0_u8; len];
    if len > 0 {
        timeout(IO_TIMEOUT, stream.read_exact(&mut payload))
            .await
            .map_err(|_| {
                BackupTransferError::Interrupted("LAN read payload timed out".to_owned())
            })??;
    }
    Ok((msg_type, payload))
}

pub(super) fn decode_u32_le(bytes: &[u8]) -> Result<u32, BackupTransferError> {
    let arr: [u8; 4] = bytes
        .try_into()
        .map_err(|_| BackupTransferError::InvalidInput("expected 4-byte u32".to_owned()))?;
    Ok(u32::from_le_bytes(arr))
}
