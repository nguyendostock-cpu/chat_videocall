//! Media upload parameter and result DTOs, including `Zeroize` + `Drop` and redacted `fmt::Debug`
//! on [`UploadStagedE2eeMediaParams`] (`SEC-W53-M02`).

use std::fmt;
use std::path::PathBuf;

use zeroize::Zeroize;

use crate::media::e2ee_stream::{CME1_KEY_LEN, CME1_NONCE_PREFIX_LEN};
use crate::transport::MediaUsageScope;

/// Input descriptor for direct upload of a local file (e.g. avatar or immediate upload).
#[derive(Debug, Clone)]
pub struct UploadMediaParams {
    pub usage_scope: MediaUsageScope,
    pub conversation_id: Option<String>,
    pub local_file_path: PathBuf,
    pub media_kind: String,
    pub generate_thumbnail: bool,
    pub now_ms: i64,
}

/// Input descriptor for 0-ms offline-first staging of an outbound message attachment.
#[derive(Debug, Clone)]
pub struct StageOutboundMediaParams {
    pub client_msg_id: String,
    pub conversation_id: String,
    pub local_file_path: PathBuf,
    pub preserve_original_quality: bool,
    pub now_ms: i64,
}

/// Sanitized & sandbox-staged media artifact ready for immediate local display and async upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedMediaArtifact {
    pub file_name: String,
    pub media_kind: String,
    pub mime_type: String,
    pub staged_path: PathBuf,
    pub thumbnail_path: Option<PathBuf>,
    pub size_bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub sha256_hex: String,
}

/// Input descriptor for the outbox worker uploading a previously staged `SEND_MEDIA` file.
#[derive(Debug, Clone)]
pub struct UploadStagedMediaParams {
    pub client_msg_id: String,
    pub conversation_id: String,
    pub staged_file_path: PathBuf,
    pub file_name: String,
    pub media_kind: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub thumbnail_path: Option<PathBuf>,
    pub now_ms: i64,
}

/// Completed upload descriptor returned after `/complete` succeeds on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedMediaResult {
    pub media_id: String,
    pub detected_mime: String,
    pub actual_size_bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub sha256_hex: String,
    pub local_path: PathBuf,
    pub thumbnail_path: Option<PathBuf>,
}

/// Input descriptor for uploading a staged `SEND_MEDIA` file with `CME1` streaming E2EE.
#[derive(Clone)]
pub struct UploadStagedE2eeMediaParams {
    pub client_msg_id: String,
    pub conversation_id: String,
    pub staged_file_path: PathBuf,
    pub file_name: String,
    pub media_kind: String,
    pub mime_type: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub thumbnail_path: Option<PathBuf>,
    pub file_key: [u8; CME1_KEY_LEN],
    pub nonce_prefix: [u8; CME1_NONCE_PREFIX_LEN],
    pub thumb_key: Option<[u8; CME1_KEY_LEN]>,
    pub thumb_nonce_prefix: Option<[u8; CME1_NONCE_PREFIX_LEN]>,
    pub now_ms: i64,
}

impl Zeroize for UploadStagedE2eeMediaParams {
    fn zeroize(&mut self) {
        self.file_key.zeroize();
        self.nonce_prefix.zeroize();
        self.thumb_key.zeroize();
        self.thumb_nonce_prefix.zeroize();
    }
}

impl Drop for UploadStagedE2eeMediaParams {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for UploadStagedE2eeMediaParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadStagedE2eeMediaParams")
            .field("client_msg_id", &self.client_msg_id)
            .field("conversation_id", &self.conversation_id)
            .field("file_name", &self.file_name)
            .field("media_kind", &self.media_kind)
            .field("mime_type", &self.mime_type)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("file_key", &"[REDACTED]")
            .field("nonce_prefix", &"[REDACTED]")
            .field("thumb_key", &"[REDACTED]")
            .field("thumb_nonce_prefix", &"[REDACTED]")
            .field("now_ms", &self.now_ms)
            .finish_non_exhaustive()
    }
}

/// Completed E2EE upload descriptor including both plaintext and ciphertext SHA-256 digests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedE2eeMediaResult {
    pub uploaded: UploadedMediaResult,
    pub plaintext_size_bytes: u64,
    pub plaintext_sha256: String,
    pub ciphertext_sha256: String,
    pub thumb_plaintext_sha256: Option<String>,
    pub thumb_ciphertext_sha256: Option<String>,
}

pub(super) struct UploadJob {
    pub(super) usage_scope: MediaUsageScope,
    pub(super) conversation_id: Option<String>,
    pub(super) idempotency_key: String,
    pub(super) transfer_id_override: Option<String>,
    pub(super) source_path: PathBuf,
    pub(super) remove_source_after_copy: bool,
    pub(super) file_name: String,
    pub(super) media_kind: String,
    pub(super) width: Option<u32>,
    pub(super) height: Option<u32>,
    pub(super) thumbnail_path: Option<PathBuf>,
    pub(super) now_ms: i64,
}
