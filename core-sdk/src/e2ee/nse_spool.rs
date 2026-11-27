//! iOS Notification Service Extension (`NSE`) append-only encrypted spool ingestion
//! (`US-033` AC#2, `ADR-010`, `NFR-01` — `0` `SQLite` WAL access from NSE).

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::storage::{NewMessageRecord, SqliteWriterHandle};
use crate::sync::outbox::e2ee_media_meta::{
    build_bound_e2ee_media_metadata, parse_e2ee_media_cipher_payload,
};

use super::IOS_NSE_SPOOL_EXTENSION;
use super::crypto::{
    AEAD_NONCE_LEN, AEAD_TAG_LEN, SecretKey32, aead_open, aead_seal, fill_random_array,
};
use super::error::E2eeError;

/// Magic header bytes identifying an authenticated iOS NSE spool file (`NSEP`).
pub const IOS_NSE_SPOOL_MAGIC: &[u8; 4] = b"NSEP";

/// Binary format version for `*.spool.enc` files.
pub const IOS_NSE_SPOOL_VERSION: u8 = 1;

/// Hard size cap per single `.spool.enc` file (`64 KiB`, `TigerStyle` bounded limit).
pub const MAX_SPOOL_FILE_BYTES: usize = 64 * 1024;

/// Hard file count cap scanned per ingestion call (`1_000` files).
pub const MAX_SPOOL_FILES_PER_INGEST: usize = 1_000;

const SPOOL_HEADER_LEN: usize = 4 + 1 + AEAD_NONCE_LEN;
const SPOOL_AAD: &[u8] = b"chat-ios-nse-spool-v1";

/// Decrypted message record serialized inside an append-only `*.spool.enc` file.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NseSpoolEntry {
    pub server_msg_id: String,
    pub client_msg_id: String,
    pub conversation_id: String,
    pub timeline_epoch: i64,
    pub seq_id: i64,
    pub sender_id: String,
    #[serde(default = "default_msg_type")]
    pub msg_type: String,
    pub body_text: String,
    pub created_at_ms: i64,
    pub received_at_ms: i64,
}

impl NseSpoolEntry {
    /// Converts this authenticated spool entry into a `NewMessageRecord` for `SqliteWriterHandle`.
    #[must_use]
    pub fn to_new_message_record(&self) -> NewMessageRecord {
        const BASE_META: &str =
            r#"{"source":"ios_nse_spool","is_e2ee":true,"e2ee":true,"e2ee_state":"DECRYPTED"}"#;
        let parsed_media = parse_e2ee_media_cipher_payload(&self.body_text);
        let (msg_type, body_text, metadata_json) = if let Some(ref payload) = parsed_media {
            (
                "MEDIA".to_owned(),
                (!payload.caption.is_empty()).then(|| payload.caption.clone()),
                build_bound_e2ee_media_metadata(Some(BASE_META), None, payload),
            )
        } else if self.msg_type.eq_ignore_ascii_case("MEDIA") {
            (
                "MEDIA".to_owned(),
                (!self.body_text.is_empty()).then(|| self.body_text.clone()),
                BASE_META.to_owned(),
            )
        } else {
            (
                self.msg_type.clone(),
                Some(self.body_text.clone()),
                BASE_META.to_owned(),
            )
        };
        NewMessageRecord {
            server_msg_id: Some(self.server_msg_id.clone()),
            client_msg_id: self.client_msg_id.clone(),
            conversation_id: self.conversation_id.clone(),
            timeline_epoch: self.timeline_epoch,
            seq_id: Some(self.seq_id),
            seq_sub_order: 0,
            sender_id: self.sender_id.clone(),
            msg_type,
            body_text,
            media_id: None,
            reply_to_msg_id: None,
            metadata_json,
            send_status: "SENT".to_owned(),
            edited_at_ms: None,
            revoked_at_ms: None,
            created_at_ms: self.created_at_ms,
        }
    }

    fn validate(&self) -> Result<(), E2eeError> {
        if self.server_msg_id.trim().is_empty()
            || self.client_msg_id.trim().is_empty()
            || self.conversation_id.trim().is_empty()
            || self.sender_id.trim().is_empty()
        {
            return Err(E2eeError::SpoolInvalid(
                "missing required message identifiers",
            ));
        }
        if self.timeline_epoch < 1 || self.seq_id < 0 {
            return Err(E2eeError::SpoolInvalid("invalid timeline_epoch or seq_id"));
        }
        Ok(())
    }
}

impl Drop for NseSpoolEntry {
    fn drop(&mut self) {
        self.body_text.zeroize();
    }
}

impl fmt::Debug for NseSpoolEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NseSpoolEntry")
            .field("server_msg_id", &self.server_msg_id)
            .field("conversation_id", &self.conversation_id)
            .field("timeline_epoch", &self.timeline_epoch)
            .field("seq_id", &self.seq_id)
            .field("body_text", &"[REDACTED]")
            .field("created_at_ms", &self.created_at_ms)
            .finish_non_exhaustive()
    }
}

/// Summary metrics returned after scanning/ingesting iOS NSE spool files (`api-design.md` §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NseSpoolIngestReport {
    pub files_scanned: u32,
    pub messages_ingested: u32,
    pub duplicates_skipped: u32,
    pub corrupted_skipped: u32,
    pub files_deleted: u32,
}

/// Authenticated, chronologically sorted, idempotently deduplicated batch ready for Single-Writer.
#[derive(Debug)]
pub struct NseSpoolIngestBatch {
    pub entries: Vec<NseSpoolEntry>,
    pub processed_paths: Vec<PathBuf>,
    pub report: NseSpoolIngestReport,
}

impl NseSpoolIngestBatch {
    /// Converts all deduplicated entries into [`NewMessageRecord`] rows for `SQLite` Single-Writer.
    #[must_use]
    pub fn to_new_message_records(&self) -> Vec<NewMessageRecord> {
        self.entries
            .iter()
            .map(NseSpoolEntry::to_new_message_record)
            .collect()
    }

    /// Deletes processed `*.spool.enc` files AFTER the caller commits them into `SQLite`.
    pub fn delete_processed_files(mut self) -> Result<NseSpoolIngestReport, E2eeError> {
        let mut deleted = 0_u32;
        for path in &self.processed_paths {
            match fs::remove_file(path) {
                Ok(()) => deleted = deleted.saturating_add(1),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(E2eeError::SpoolIo(err)),
            }
        }
        self.report.files_deleted = deleted;
        Ok(self.report)
    }
}

/// Writes an AEAD-encrypted `*.spool.enc` file inside `spool_dir` (mirrors iOS NSE writer).
///
/// Uses atomic temp-file + rename so Main App never reads a half-written spool file.
pub fn seal_ios_nse_spool_file(
    spool_dir: &Path,
    spool_key: &SecretKey32,
    entry: &NseSpoolEntry,
) -> Result<PathBuf, E2eeError> {
    entry.validate()?;
    fs::create_dir_all(spool_dir)?;
    let mut plaintext = serde_json::to_vec(entry)
        .map_err(|_| E2eeError::SpoolInvalid("failed to serialize spool entry"))?;
    let nonce: [u8; AEAD_NONCE_LEN] = fill_random_array()?;
    let ciphertext = aead_seal(spool_key, &nonce, SPOOL_AAD, &plaintext);
    plaintext.zeroize();
    let ciphertext = ciphertext?;

    let total_len = SPOOL_HEADER_LEN.saturating_add(ciphertext.len());
    if total_len > MAX_SPOOL_FILE_BYTES {
        return Err(E2eeError::SpoolInvalid("spool entry exceeds 64 KiB cap"));
    }

    let mut payload = Vec::with_capacity(total_len);
    payload.extend_from_slice(IOS_NSE_SPOOL_MAGIC);
    payload.push(IOS_NSE_SPOOL_VERSION);
    payload.extend_from_slice(&nonce);
    payload.extend_from_slice(&ciphertext);

    let random_suffix = hex::encode(fill_random_array::<6>()?);
    let ts_part = u64::try_from(entry.received_at_ms.max(0)).unwrap_or(0);
    let file_name = format!("{ts_part:016x}_{random_suffix}{IOS_NSE_SPOOL_EXTENSION}");
    let final_path = spool_dir.join(&file_name);
    let temp_path = spool_dir.join(format!(".{file_name}.tmp"));

    fs::write(&temp_path, &payload)?;
    fs::rename(&temp_path, &final_path)?;
    Ok(final_path)
}

/// Scans `spool_dir` for `*.spool.enc` files in chronological order, authenticates and decrypts
/// them via AEAD, deduplicates idempotently, and returns a batch for Single-Writer persistence.
///
/// Corrupted/tampered files or wrong-key files are never ingested and are left untouched on disk
/// so legitimate spool entries are never lost on transient errors.
pub fn ingest_ios_nse_spool(
    spool_dir: &Path,
    spool_key: &SecretKey32,
) -> Result<NseSpoolIngestBatch, E2eeError> {
    let files = collect_sorted_spool_files(spool_dir)?;
    let mut report = NseSpoolIngestReport::default();
    let mut decoded: Vec<(NseSpoolEntry, PathBuf)> = Vec::new();

    for path in files {
        report.files_scanned = report.files_scanned.saturating_add(1);
        match read_and_decrypt_spool_file(&path, spool_key) {
            Ok(entry) => decoded.push((entry, path)),
            Err(_) => report.corrupted_skipped = report.corrupted_skipped.saturating_add(1),
        }
    }

    decoded.sort_by(|(a, path_a), (b, path_b)| {
        (a.created_at_ms, a.timeline_epoch, a.seq_id, path_a).cmp(&(
            b.created_at_ms,
            b.timeline_epoch,
            b.seq_id,
            path_b,
        ))
    });

    let mut seen_server_ids: HashSet<String> = HashSet::new();
    let mut seen_client_keys: HashSet<(String, String)> = HashSet::new();
    let mut entries = Vec::with_capacity(decoded.len());
    let mut processed_paths = Vec::with_capacity(decoded.len());

    for (entry, path) in decoded {
        let client_key = (entry.conversation_id.clone(), entry.client_msg_id.clone());
        let is_dup = !seen_server_ids.insert(entry.server_msg_id.clone())
            || !seen_client_keys.insert(client_key);
        processed_paths.push(path);
        if is_dup {
            report.duplicates_skipped = report.duplicates_skipped.saturating_add(1);
            continue;
        }
        report.messages_ingested = report.messages_ingested.saturating_add(1);
        entries.push(entry);
    }

    Ok(NseSpoolIngestBatch {
        entries,
        processed_paths,
        report,
    })
}

/// End-to-end Main App entrypoint: decrypts `*.spool.enc` files, merges idempotently into `SQLite`
/// exclusively via `SqliteWriterHandle`, and deletes processed spool files only after commit.
pub async fn ingest_ios_nse_spool_into_writer(
    spool_dir: &Path,
    spool_key: &SecretKey32,
    writer: &SqliteWriterHandle,
) -> Result<NseSpoolIngestReport, E2eeError> {
    let batch = ingest_ios_nse_spool(spool_dir, spool_key)?;
    if !batch.entries.is_empty() {
        let records = batch.to_new_message_records();
        let _ = writer.upsert_messages_batch(records).await?;
    }
    batch.delete_processed_files()
}

fn collect_sorted_spool_files(spool_dir: &Path) -> Result<Vec<PathBuf>, E2eeError> {
    if !spool_dir.exists() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    for entry_res in fs::read_dir(spool_dir)? {
        let entry = entry_res?;
        let file_type = entry.file_type()?;
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.ends_with(IOS_NSE_SPOOL_EXTENSION) {
            continue;
        }
        files.push(path);
        if files.len() >= MAX_SPOOL_FILES_PER_INGEST {
            break;
        }
    }
    files.sort();
    Ok(files)
}

fn read_and_decrypt_spool_file(
    path: &Path,
    spool_key: &SecretKey32,
) -> Result<NseSpoolEntry, E2eeError> {
    let meta = fs::metadata(path)?;
    if meta.len() > u64::try_from(MAX_SPOOL_FILE_BYTES).unwrap_or(u64::MAX) {
        return Err(E2eeError::SpoolInvalid("spool file exceeds 64 KiB cap"));
    }
    let raw = fs::read(path)?;
    if raw.len() < SPOOL_HEADER_LEN.saturating_add(AEAD_TAG_LEN) {
        return Err(E2eeError::SpoolInvalid("spool file truncated"));
    }
    let magic = raw
        .get(..4)
        .ok_or(E2eeError::SpoolInvalid("missing magic"))?;
    if magic != IOS_NSE_SPOOL_MAGIC {
        return Err(E2eeError::SpoolInvalid("invalid spool magic"));
    }
    let version = raw
        .get(4)
        .copied()
        .ok_or(E2eeError::SpoolInvalid("missing version"))?;
    if version != IOS_NSE_SPOOL_VERSION {
        return Err(E2eeError::SpoolInvalid("unsupported spool version"));
    }
    let nonce_slice = raw
        .get(5..SPOOL_HEADER_LEN)
        .ok_or(E2eeError::SpoolInvalid("missing nonce"))?;
    let nonce: [u8; AEAD_NONCE_LEN] = nonce_slice
        .try_into()
        .map_err(|_| E2eeError::SpoolInvalid("invalid nonce length"))?;
    let ct = raw
        .get(SPOOL_HEADER_LEN..)
        .ok_or(E2eeError::SpoolInvalid("missing ciphertext"))?;

    let plaintext = aead_open(spool_key, &nonce, SPOOL_AAD, ct)?;
    let entry: NseSpoolEntry = serde_json::from_slice(plaintext.expose())
        .map_err(|_| E2eeError::SpoolInvalid("malformed decrypted spool json"))?;
    entry.validate()?;
    Ok(entry)
}

fn default_msg_type() -> String {
    "TEXT".to_owned()
}

#[cfg(test)]
#[path = "nse_spool_tests.rs"]
mod tests;
