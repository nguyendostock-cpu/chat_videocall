//! Direct LAN TCP receiver with `backup_transfer_state` resumable checkpointing (`resume_from_chunk`),
//! SAS/SHA-256 verification, atomic DB merge, and clean rollback (`US-032` AC#3).

use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::storage::DbConnectionFactory;

use super::BackupTransferError;
use super::archive::{BackupPayload, ExportedTombstone, ImportReport, merge_snapshot_into_db};
use super::checkpoint_store::{
    TransferCheckpoint, load_checkpoint, mark_checkpoint_status, rollback_transfer,
    upsert_checkpoint,
};
use super::lan_crypto::{
    EphemeralKeyPair, LanSessionKeys, QrPairingPayload, validate_lan_session_id,
};
use super::lan_wire::{
    CONNECT_TIMEOUT, LAN_SAS_PROBE_SENTINEL, MSG_CHUNK_ACK, MSG_CHUNK_DATA, MSG_COMPLETE,
    decode_u32_le, read_frame, read_server_hello, write_client_hello, write_frame,
};

pub use super::lan_sender::{LanSendOutcome, LanTransferSender, detect_local_lan_ipv4};

/// Options controlling a LAN transfer receive/resume attempt.
#[derive(Debug, Clone, Default)]
pub struct LanReceiveOptions {
    /// Optional extra revocation tombstones to enforce on commit.
    pub extra_tombstones: Vec<ExportedTombstone>,
    /// Optional cap on chunks accepted in this connection (used to pause/resume cleanly).
    pub max_chunks_this_attempt: Option<u32>,
    /// Logical timestamp recorded on checkpoint updates.
    pub now_ms: i64,
}

/// Outcome of a receiver-side LAN transfer attempt (completed or paused at checkpoint).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanReceiveOutcome {
    /// All chunks verified and atomically merged into destination `SQLite` DB.
    Completed {
        sas_code: String,
        resumed_from_chunk: u32,
        chunks_received_now: u32,
        report: ImportReport,
    },
    /// Transfer paused or interrupted cleanly with a persisted `backup_transfer_state` checkpoint.
    PausedAtCheckpoint {
        sas_code: String,
        completed_chunks: u32,
        total_chunks: u32,
        next_resume_chunk: u32,
    },
}

/// Performs a lightweight X25519 SAS pairing probe against Device A using `LAN_SAS_PROBE_SENTINEL`,
/// verifying that both Device A and Device B derive the exact same 6-digit SAS code before transfer.
pub async fn probe_lan_transfer_sas(
    qr: &QrPairingPayload,
    receiver_keypair: &EphemeralKeyPair,
) -> Result<String, BackupTransferError> {
    qr.validate()?;
    let (_stream, keys) =
        connect_and_handshake(qr, LAN_SAS_PROBE_SENTINEL, Some(receiver_keypair.clone())).await?;
    Ok(keys.sas_code().to_owned())
}

/// Connects to Device A using `qr`, resumes from any persisted `backup_transfer_state`
/// checkpoint (`resume_from_chunk`), verifies SAS & SHA-256, and atomically merges into DB B.
pub async fn receive_lan_transfer(
    db_factory: &DbConnectionFactory,
    qr: &QrPairingPayload,
    options: &LanReceiveOptions,
) -> Result<LanReceiveOutcome, BackupTransferError> {
    receive_lan_transfer_with_keypair(db_factory, qr, options, None).await
}

/// Variant of [`receive_lan_transfer`] allowing a caller to reuse a pre-generated ephemeral
/// `X25519` keypair from QR pairing preview so the handshake SAS matches verbatim (`SEC-G4-H02`).
pub async fn receive_lan_transfer_with_keypair(
    db_factory: &DbConnectionFactory,
    qr: &QrPairingPayload,
    options: &LanReceiveOptions,
    receiver_keypair: Option<EphemeralKeyPair>,
) -> Result<LanReceiveOutcome, BackupTransferError> {
    qr.validate()?;
    let mut conn = db_factory.open_writer()?;
    let staging_path = staging_part_path(&db_factory.config().db_path, &qr.session_id)?;
    let existing = load_checkpoint(&conn, &qr.session_id)?;
    let resume_from = existing
        .as_ref()
        .filter(|_| staging_path.exists())
        .map_or(0, TransferCheckpoint::next_resume_chunk);

    let (mut stream, keys) = connect_and_handshake(qr, resume_from, receiver_keypair).await?;
    let mut cp = prepare_checkpoint(
        existing,
        qr,
        &staging_path,
        keys.sas_code(),
        resume_from,
        options.now_ms,
    );
    upsert_checkpoint(&conn, &cp)?;

    let mut ctx = ReceiveLoopCtx {
        conn: &conn,
        staging_path: &staging_path,
        qr,
        keys: &keys,
        cp: &mut cp,
        options,
    };

    match receive_chunk_loop(&mut stream, &mut ctx, resume_from).await? {
        LoopStatus::Paused => Ok(LanReceiveOutcome::PausedAtCheckpoint {
            sas_code: keys.sas_code().to_owned(),
            completed_chunks: u32::try_from(cp.completed_chunks.max(0)).unwrap_or(0),
            total_chunks: qr.total_chunks,
            next_resume_chunk: cp.next_resume_chunk(),
        }),
        LoopStatus::Done { received_now } => {
            let report = finalize_staging_import(
                &mut conn,
                &staging_path,
                qr,
                &options.extra_tombstones,
                options.now_ms,
            )?;
            let _ = write_frame(&mut stream, MSG_COMPLETE, &[]).await;
            Ok(LanReceiveOutcome::Completed {
                sas_code: keys.sas_code().to_owned(),
                resumed_from_chunk: resume_from,
                chunks_received_now: received_now,
                report,
            })
        }
    }
}

/// Cancels a paused/failed LAN transfer, deleting its partial staging file cleanly while leaving
/// destination `SQLite` conversations and messages completely uncorrupted.
pub fn cancel_and_rollback_lan_transfer(
    db_factory: &DbConnectionFactory,
    session_id: &str,
    now_ms: i64,
) -> Result<(), BackupTransferError> {
    validate_lan_session_id(session_id)?;
    let conn = db_factory.open_writer()?;
    rollback_transfer(&conn, session_id, "CANCELED", now_ms)
}

enum LoopStatus {
    Paused,
    Done { received_now: u32 },
}

struct ReceiveLoopCtx<'a> {
    conn: &'a rusqlite::Connection,
    staging_path: &'a Path,
    qr: &'a QrPairingPayload,
    keys: &'a LanSessionKeys,
    cp: &'a mut TransferCheckpoint,
    options: &'a LanReceiveOptions,
}

async fn connect_and_handshake(
    qr: &QrPairingPayload,
    resume_from: u32,
    receiver_keypair: Option<EphemeralKeyPair>,
) -> Result<(TcpStream, LanSessionKeys), BackupTransferError> {
    let keypair = match receiver_keypair {
        Some(kp) => kp,
        None => EphemeralKeyPair::generate()?,
    };
    let sender_pub = qr.sender_public_bytes()?;
    let session_nonce = qr.session_nonce_bytes()?;
    let shared = keypair.diffie_hellman(&sender_pub)?;
    let keys = LanSessionKeys::derive(
        shared,
        &qr.session_id,
        &session_nonce,
        &sender_pub,
        keypair.public_bytes(),
    )?;

    let mut stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(&qr.lan_addr))
        .await
        .map_err(|_| BackupTransferError::Interrupted("LAN TCP connect timed out".to_owned()))??;
    write_client_hello(
        &mut stream,
        keypair.public_bytes(),
        &qr.session_id,
        resume_from,
    )
    .await?;

    let (server_sas, server_total, server_resume) = read_server_hello(&mut stream).await?;
    if server_sas != keys.sas_code()
        || server_total != qr.total_chunks
        || server_resume != resume_from
    {
        return Err(BackupTransferError::AuthenticationFailed(
            "LAN handshake SAS or metadata mismatch".to_owned(),
        ));
    }
    Ok((stream, keys))
}

async fn receive_chunk_loop(
    stream: &mut TcpStream,
    ctx: &mut ReceiveLoopCtx<'_>,
    resume_from: u32,
) -> Result<LoopStatus, BackupTransferError> {
    let mut received_now = 0_u32;
    let chunk_size = u64::from(ctx.qr.chunk_size_bytes);

    for expected_idx in resume_from..ctx.qr.total_chunks {
        if ctx
            .options
            .max_chunks_this_attempt
            .is_some_and(|cap| received_now >= cap)
        {
            "PAUSED".clone_into(&mut ctx.cp.status);
            upsert_checkpoint(ctx.conn, ctx.cp)?;
            return Ok(LoopStatus::Paused);
        }

        let Ok((msg_type, payload)) = read_frame(stream).await else {
            "PAUSED".clone_into(&mut ctx.cp.status);
            upsert_checkpoint(ctx.conn, ctx.cp)?;
            return Ok(LoopStatus::Paused);
        };
        if msg_type != MSG_CHUNK_DATA || payload.len() < 4 {
            return Err(BackupTransferError::Interrupted(
                "malformed LAN chunk frame".to_owned(),
            ));
        }

        let (idx_bytes, sealed) = payload.split_at(4);
        let chunk_idx = decode_u32_le(idx_bytes)?;
        if chunk_idx != expected_idx {
            return Err(BackupTransferError::IntegrityCheckFailed(format!(
                "out-of-order LAN chunk {chunk_idx}, expected {expected_idx}"
            )));
        }

        let plain =
            ctx.keys
                .open_chunk(&ctx.qr.session_id, chunk_idx, ctx.qr.total_chunks, sealed)?;
        write_staging_chunk(ctx.staging_path, u64::from(chunk_idx) * chunk_size, &plain)?;

        ctx.cp.last_acked_chunk_idx = i64::from(chunk_idx);
        ctx.cp.completed_chunks = i64::from(chunk_idx + 1);
        ctx.cp.transferred_bytes = ctx
            .cp
            .transferred_bytes
            .saturating_add(i64::try_from(plain.len()).unwrap_or(0));
        ctx.cp.updated_at_ms = ctx.options.now_ms;
        upsert_checkpoint(ctx.conn, ctx.cp)?;

        write_frame(stream, MSG_CHUNK_ACK, &chunk_idx.to_le_bytes()).await?;
        received_now = received_now.saturating_add(1);
    }

    Ok(LoopStatus::Done { received_now })
}

fn prepare_checkpoint(
    existing: Option<TransferCheckpoint>,
    qr: &QrPairingPayload,
    staging_path: &Path,
    sas_code: &str,
    resume_from: u32,
    now_ms: i64,
) -> TransferCheckpoint {
    let mut cp = existing.unwrap_or_else(|| TransferCheckpoint {
        session_id: qr.session_id.clone(),
        direction: "LAN_RECV".to_owned(),
        peer_sas_code: Some(sas_code.to_owned()),
        chunk_size_bytes: i64::from(qr.chunk_size_bytes),
        total_chunks: i64::from(qr.total_chunks),
        completed_chunks: i64::from(resume_from),
        last_acked_chunk_idx: i64::from(resume_from) - 1,
        total_bytes: i64::try_from(qr.total_bytes).unwrap_or(0),
        transferred_bytes: 0,
        archive_sha256_hex: Some(qr.archive_sha256_hex.clone()),
        temp_file_path: Some(staging_path.to_string_lossy().into_owned()),
        status: "IN_PROGRESS".to_owned(),
        started_at_ms: now_ms,
        updated_at_ms: now_ms,
    });
    cp.peer_sas_code = Some(sas_code.to_owned());
    "IN_PROGRESS".clone_into(&mut cp.status);
    cp.updated_at_ms = now_ms;
    cp
}

fn finalize_staging_import(
    conn: &mut rusqlite::Connection,
    staging_path: &Path,
    qr: &QrPairingPayload,
    extra_tombstones: &[ExportedTombstone],
    now_ms: i64,
) -> Result<ImportReport, BackupTransferError> {
    let raw = fs::read(staging_path)?;
    if hex::encode(Sha256::digest(&raw)) != qr.archive_sha256_hex {
        rollback_transfer(conn, &qr.session_id, "FAILED", now_ms)?;
        return Err(BackupTransferError::IntegrityCheckFailed(
            "LAN reassembled archive SHA-256 mismatch; rolled back".to_owned(),
        ));
    }

    let payload: BackupPayload = serde_json::from_slice(&raw)
        .map_err(|err| BackupTransferError::Serialization(err.to_string()))?;
    let report = merge_snapshot_into_db(conn, &payload, extra_tombstones)?;
    if staging_path.exists() {
        fs::remove_file(staging_path)?;
    }
    mark_checkpoint_status(conn, &qr.session_id, "COMPLETED", now_ms)?;
    Ok(report)
}

fn staging_part_path(db_path: &Path, session_id: &str) -> Result<PathBuf, BackupTransferError> {
    validate_lan_session_id(session_id)?;
    let parent = db_path.parent().unwrap_or_else(|| Path::new("."));
    Ok(parent.join(format!("{session_id}.lan.part")))
}

fn write_staging_chunk(path: &Path, offset: u64, data: &[u8]) -> Result<(), BackupTransferError> {
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(data)?;
    file.sync_data()?;
    Ok(())
}
