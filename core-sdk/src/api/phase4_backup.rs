//! Phase 4 Encrypted Local Backup (AEAD) and LAN QR Resumable Transfer (`60%` resume + rollback)
//! FRB v2 APIs (`US-032`, `ADR-010`, `api-design.md` §4.2, `BLK-G3-P4-02`).
// FRB v2 requires owned parameters at the FFI boundary.
#![allow(clippy::needless_pass_by_value)]

use std::path::PathBuf;
use std::sync::Arc;

use chrono::Utc;

use crate::backup_transfer::{
    BackupKdfParams, EphemeralKeyPair, LAN_SAS_PROBE_SENTINEL, LAN_TRANSFER_CHUNK_SIZE_BYTES,
    LanReceiveOptions, LanReceiveOutcome, LanTransferSender, QrPairingPayload,
    cancel_and_rollback_lan_transfer, export_encrypted_backup as core_export_backup,
    import_encrypted_backup as core_import_backup, probe_lan_transfer_sas,
    receive_lan_transfer_with_keypair, validate_lan_session_id,
};
use crate::secrets::SecretString;

use super::dto_phase4::{
    BackupExportReportDto, BackupImportReportDto, LanTransferProgressDto, LanTransferSessionDto,
};
use super::error::{CoreError, CoreErrorCode};
use super::phase4_headroom::{
    ensure_backup_file_headroom, ensure_db_operation_headroom, ensure_payload_headroom,
};
use super::phase4_state::Phase4RuntimeState;
use super::runtime::get_runtime;

/// Exports local chat history to a `64 KiB`-chunked AEAD backup file (`US-032` AC#2).
pub async fn export_encrypted_backup(
    dest_path: String,
    passphrase: String,
) -> Result<BackupExportReportDto, CoreError> {
    if dest_path.trim().is_empty() || passphrase.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    ensure_db_operation_headroom(&rt).await?;
    let factory = rt.phase4().build_db_factory(rt.config());
    let output_path = PathBuf::from(&dest_path);
    let secret = SecretString::new(passphrase);
    let now_ms = Utc::now().timestamp_millis();

    let summary = tokio::task::spawn_blocking(move || {
        core_export_backup(
            &factory,
            &output_path,
            &secret,
            BackupKdfParams::default(),
            now_ms,
        )
    })
    .await
    .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))??;

    Ok(BackupExportReportDto {
        archive_path: dest_path,
        archive_size_bytes: summary.encrypted_file_bytes,
        message_count: u64::try_from(summary.messages_exported).unwrap_or(0),
        sha256_hex: summary.archive_sha256_hex,
    })
}

/// Verifies integrity, decrypts, and idempotently merges an AEAD backup with `FTS5` rebuild (`US-032`).
pub async fn import_encrypted_backup(
    src_path: String,
    passphrase: String,
) -> Result<BackupImportReportDto, CoreError> {
    if src_path.trim().is_empty() || passphrase.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let input_path = PathBuf::from(&src_path);
    ensure_backup_file_headroom(&rt, &input_path).await?;
    let factory = rt.phase4().build_db_factory(rt.config());
    let secret = SecretString::new(passphrase);

    let report = tokio::task::spawn_blocking(move || {
        core_import_backup(&factory, &input_path, &secret, &[])
    })
    .await
    .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))??;

    Ok(BackupImportReportDto {
        imported_messages: u64::try_from(report.messages_inserted).unwrap_or(0),
        deduplicated_messages: u64::try_from(report.messages_deduplicated).unwrap_or(0),
        tombstones_applied: u64::try_from(report.tombstones_applied).unwrap_or(0),
        fts_reindexed: report.fts_reindexed,
    })
}

/// Starts a LAN QR Transfer sender on Device A bound to `0.0.0.0:<port>` with auto-detected LAN
/// IPv4 address (`BLK-G3-P4-02`). `sas_code` remains empty until Device B scans and probes X25519.
pub async fn lan_transfer_start_sender(
    bind_port: Option<u16>,
) -> Result<LanTransferSessionDto, CoreError> {
    let rt = get_runtime()?;
    let factory = rt.phase4().build_db_factory(rt.config());
    let bind_addr = format!("0.0.0.0:{}", bind_port.unwrap_or(0));
    let now_ms = Utc::now().timestamp_millis();

    let sender = Arc::new(
        LanTransferSender::bind_and_prepare(
            &factory,
            &bind_addr,
            LAN_TRANSFER_CHUNK_SIZE_BYTES,
            now_ms,
        )
        .await?,
    );
    let qr = sender.qr_payload().clone();
    let qr_uri = qr.to_qr_uri()?;
    let listen_addr = qr.lan_addr.clone();
    let session_id = qr.session_id.clone();
    let phase4_ref = rt.phase4_arc();

    {
        let mut lan = rt.phase4().lan_transfer().lock().await;
        lan.sender = Some(Arc::clone(&sender));
        lan.active_session_id = Some(session_id.clone());
        lan.active_qr = Some(qr.clone());
        lan.receiver_keypair = None;
        lan.pending_sas = None;
        lan.sender_done_chunks = 0;
        lan.sender_completed = false;
    }

    tokio::spawn(run_sender_accept_loop(sender, phase4_ref, session_id));

    Ok(LanTransferSessionDto {
        session_id: qr.session_id,
        qr_payload: qr_uri,
        sas_code: String::new(),
        listen_addr,
        total_chunks: qr.total_chunks,
        total_bytes: qr.total_bytes,
    })
}

/// Returns Device A's live LAN QR sender status including the real X25519-derived 6-digit SAS
/// once Device B scans the QR code, plus chunk transfer progress (`BLK-G3-P4-02`).
pub async fn lan_transfer_get_sender_status() -> Result<LanTransferProgressDto, CoreError> {
    let rt = get_runtime()?;
    let lan = rt.phase4().lan_transfer().lock().await;
    let Some(ref qr) = lan.active_qr else {
        return Err(CoreError::from_code(CoreErrorCode::NotFound));
    };
    let done_chunks = lan.sender_done_chunks.min(qr.total_chunks);
    let bytes_transferred = if lan.sender_completed {
        qr.total_bytes
    } else {
        u64::from(done_chunks)
            .saturating_mul(u64::from(qr.chunk_size_bytes))
            .min(qr.total_bytes)
    };
    let state = if lan.sender_completed {
        "COMPLETED"
    } else if done_chunks > 0 {
        "IN_PROGRESS"
    } else if lan.pending_sas.is_some() {
        "PAIRED"
    } else {
        "WAITING_FOR_PEER"
    };

    Ok(LanTransferProgressDto {
        session_id: qr.session_id.clone(),
        direction: "LAN_SEND".to_owned(),
        sas_code: lan.pending_sas.clone().unwrap_or_default(),
        completed_chunks: done_chunks,
        total_chunks: qr.total_chunks,
        bytes_transferred,
        total_bytes: qr.total_bytes,
        state: state.to_owned(),
        merged_messages: 0,
        deduplicated_messages: 0,
        tombstones_applied: 0,
    })
}

/// Parses a scanned LAN QR URI on Device B, sends Device B's ephemeral X25519 public key to
/// Device A via lightweight SAS probe, and returns the exact matching 6-digit SAS (`BLK-G3-P4-02`).
pub async fn lan_transfer_prepare_receiver(
    qr_payload: String,
) -> Result<LanTransferSessionDto, CoreError> {
    if qr_payload.trim().is_empty() {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    let rt = get_runtime()?;
    let qr = QrPairingPayload::from_qr_uri(qr_payload.trim())?;
    let receiver_kp = EphemeralKeyPair::generate()?;
    let sas_code = probe_lan_transfer_sas(&qr, &receiver_kp).await?;

    let mut lan = rt.phase4().lan_transfer().lock().await;
    lan.active_session_id = Some(qr.session_id.clone());
    lan.active_qr = Some(qr.clone());
    lan.receiver_keypair = Some(receiver_kp);
    lan.pending_sas = Some(sas_code.clone());

    Ok(LanTransferSessionDto {
        session_id: qr.session_id,
        qr_payload: qr_payload.trim().to_owned(),
        sas_code,
        listen_addr: qr.lan_addr,
        total_chunks: qr.total_chunks,
        total_bytes: qr.total_bytes,
    })
}

/// Connects to Device A using `qr_payload`, transfers AEAD chunks, and merges atomically (`US-032`).
pub async fn lan_transfer_start_receiver(
    qr_payload: String,
) -> Result<LanTransferProgressDto, CoreError> {
    let qr = resolve_qr_payload(&qr_payload).await?;
    let rt = get_runtime()?;
    ensure_payload_headroom(&rt, qr.total_bytes).await?;
    run_receiver_attempt(&qr).await
}

/// Resumes an interrupted LAN transfer (e.g. from `60%` checkpoint) using persisted state (`US-032`).
pub async fn lan_transfer_resume(
    session_id: String,
    qr_payload: String,
) -> Result<LanTransferProgressDto, CoreError> {
    let trimmed_sid = session_id.trim();
    if !trimmed_sid.is_empty() {
        validate_lan_session_id(trimmed_sid)?;
    }
    let qr = resolve_qr_payload(&qr_payload).await?;
    if !trimmed_sid.is_empty() && qr.session_id != trimmed_sid {
        return Err(CoreError::invalid_input("error.common.invalid_input"));
    }
    run_receiver_attempt(&qr).await
}

/// Cancels an active/paused LAN transfer and deletes staging files cleanly without touching DB (`US-032`).
pub async fn lan_transfer_cancel(session_id: String) -> Result<(), CoreError> {
    let trimmed_sid = session_id.trim();
    if !trimmed_sid.is_empty() {
        validate_lan_session_id(trimmed_sid)?;
    }
    let rt = get_runtime()?;
    let resolved_sid = {
        let mut lan = rt.phase4().lan_transfer().lock().await;
        lan.sender = None;
        let active = lan.active_session_id.take();
        lan.active_qr = None;
        lan.receiver_keypair = None;
        lan.pending_sas = None;
        lan.sender_done_chunks = 0;
        lan.sender_completed = false;
        if trimmed_sid.is_empty() {
            active.unwrap_or_default()
        } else {
            trimmed_sid.to_owned()
        }
    };
    if resolved_sid.is_empty() {
        return Ok(());
    }
    validate_lan_session_id(&resolved_sid)?;
    let factory = rt.phase4().build_db_factory(rt.config());
    let now_ms = Utc::now().timestamp_millis();
    tokio::task::spawn_blocking(move || {
        cancel_and_rollback_lan_transfer(&factory, &resolved_sid, now_ms)
    })
    .await
    .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))??;
    Ok(())
}

async fn run_sender_accept_loop(
    sender: Arc<LanTransferSender>,
    phase4_ref: Arc<Phase4RuntimeState>,
    session_id: String,
) {
    for _ in 0..8 {
        let still_active = {
            let lan = phase4_ref.lan_transfer().lock().await;
            lan.active_session_id.as_deref() == Some(session_id.as_str())
        };
        if !still_active {
            break;
        }
        match sender.serve_next_connection().await {
            Ok(outcome) => {
                let mut lan = phase4_ref.lan_transfer().lock().await;
                lan.pending_sas = Some(outcome.sas_code.clone());
                if outcome.resumed_from_chunk != LAN_SAS_PROBE_SENTINEL {
                    let progressed = outcome
                        .resumed_from_chunk
                        .saturating_add(outcome.chunks_sent);
                    lan.sender_done_chunks = lan.sender_done_chunks.max(progressed);
                }
                if outcome.completed {
                    lan.sender_completed = true;
                    break;
                }
            }
            Err(_) => break,
        }
    }
}

async fn resolve_qr_payload(raw: &str) -> Result<QrPairingPayload, CoreError> {
    let trimmed = raw.trim();
    if !trimmed.is_empty() {
        return Ok(QrPairingPayload::from_qr_uri(trimmed)?);
    }
    let rt = get_runtime()?;
    let lan = rt.phase4().lan_transfer().lock().await;
    lan.active_qr
        .clone()
        .ok_or_else(|| CoreError::invalid_input("error.common.invalid_input"))
}

async fn run_receiver_attempt(qr: &QrPairingPayload) -> Result<LanTransferProgressDto, CoreError> {
    let rt = get_runtime()?;
    let receiver_kp = {
        let lan = rt.phase4().lan_transfer().lock().await;
        if lan.active_session_id.as_deref() == Some(qr.session_id.as_str()) {
            lan.receiver_keypair.clone()
        } else {
            None
        }
    };
    let factory = rt.phase4().build_db_factory(rt.config());
    let qr_owned = qr.clone();
    let options = LanReceiveOptions {
        extra_tombstones: Vec::new(),
        max_chunks_this_attempt: None,
        now_ms: Utc::now().timestamp_millis(),
    };
    let outcome = tokio::task::spawn_blocking(move || {
        let local_rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
        local_rt
            .block_on(receive_lan_transfer_with_keypair(
                &factory,
                &qr_owned,
                &options,
                receiver_kp,
            ))
            .map_err(CoreError::from)
    })
    .await
    .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))??;
    Ok(map_lan_outcome(qr, outcome))
}

fn map_lan_outcome(qr: &QrPairingPayload, outcome: LanReceiveOutcome) -> LanTransferProgressDto {
    match outcome {
        LanReceiveOutcome::Completed {
            sas_code, report, ..
        } => LanTransferProgressDto {
            session_id: qr.session_id.clone(),
            direction: "LAN_RECV".to_owned(),
            sas_code,
            completed_chunks: qr.total_chunks,
            total_chunks: qr.total_chunks,
            bytes_transferred: qr.total_bytes,
            total_bytes: qr.total_bytes,
            state: "COMPLETED".to_owned(),
            merged_messages: u64::try_from(report.messages_inserted).unwrap_or(0),
            deduplicated_messages: u64::try_from(report.messages_deduplicated).unwrap_or(0),
            tombstones_applied: u64::try_from(report.tombstones_applied).unwrap_or(0),
        },
        LanReceiveOutcome::PausedAtCheckpoint {
            sas_code,
            completed_chunks,
            total_chunks,
            ..
        } => {
            let bytes = u64::from(completed_chunks)
                .saturating_mul(u64::from(qr.chunk_size_bytes))
                .min(qr.total_bytes);
            LanTransferProgressDto {
                session_id: qr.session_id.clone(),
                direction: "LAN_RECV".to_owned(),
                sas_code,
                completed_chunks,
                total_chunks,
                bytes_transferred: bytes,
                total_bytes: qr.total_bytes,
                state: "PAUSED".to_owned(),
                merged_messages: 0,
                deduplicated_messages: 0,
                tombstones_applied: 0,
            }
        }
    }
}
