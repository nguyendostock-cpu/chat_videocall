//! Offline AEAD backup seal/open subcommands (`chat-admin-cli backup-seal` / `backup-open`,
//! `SEC-G2-L03`, `ADR-010`, `0` OpenSSL).

use std::path::{Path, PathBuf};

use clap::Args;
use serde_json::json;

use chat_common::backup_aead::{BackupKdfParams, open_file, seal_file};
use chat_common::error::AppError;
use chat_common::security::Redacted;

/// Default environment variable holding the AEAD backup passphrase (never passed via CLI argv).
pub(crate) const DEFAULT_BACKUP_PASSPHRASE_ENV: &str = "BACKUP_ENCRYPTION_PASSPHRASE";

/// Shared CLI arguments for `backup-seal` and `backup-open`.
#[derive(Debug, Clone, Args, PartialEq, Eq)]
pub(crate) struct BackupCryptoArgs {
    /// Source file path to encrypt (`backup-seal`) or decrypt (`backup-open`).
    #[arg(short, long)]
    pub(crate) input: PathBuf,
    /// Destination file path written atomically after AEAD verification.
    #[arg(short, long)]
    pub(crate) output: PathBuf,
    /// Environment variable name holding the backup passphrase.
    #[arg(long, default_value = DEFAULT_BACKUP_PASSPHRASE_ENV)]
    pub(crate) passphrase_env: String,
    /// Optional path to a file containing the passphrase (takes precedence over `--passphrase-env`).
    #[arg(long)]
    pub(crate) passphrase_file: Option<PathBuf>,
}

/// Seals `args.input` to `args.output` with production `Argon2id` + `ChaCha20-Poly1305` AEAD.
pub(crate) async fn run_backup_seal(args: BackupCryptoArgs) -> Result<String, AppError> {
    run_backup_seal_with_kdf(args, BackupKdfParams::production()).await
}

/// Seals `args.input` to `args.output` using explicit `BackupKdfParams`.
pub(crate) async fn run_backup_seal_with_kdf(
    args: BackupCryptoArgs,
    kdf: BackupKdfParams,
) -> Result<String, AppError> {
    let passphrase = resolve_passphrase(args.passphrase_file.as_deref(), &args.passphrase_env)?;
    let input = args.input;
    let output = args.output;
    let summary = tokio::task::spawn_blocking(move || seal_file(&input, &output, &passphrase, kdf))
        .await
        .map_err(|err| AppError::Internal(Box::new(err)))??;

    Ok(json!({
        "action": "backup-seal",
        "plaintext_bytes": summary.plaintext_bytes,
        "sealed_bytes": summary.sealed_bytes,
        "chunk_count": summary.chunk_count,
    })
    .to_string())
}

/// Verifies AEAD tags and decrypts `args.input` to `args.output` atomically.
pub(crate) async fn run_backup_open(args: BackupCryptoArgs) -> Result<String, AppError> {
    let passphrase = resolve_passphrase(args.passphrase_file.as_deref(), &args.passphrase_env)?;
    let input = args.input;
    let output = args.output;
    let summary = tokio::task::spawn_blocking(move || open_file(&input, &output, &passphrase))
        .await
        .map_err(|err| AppError::Internal(Box::new(err)))??;

    Ok(json!({
        "action": "backup-open",
        "plaintext_bytes": summary.plaintext_bytes,
        "sealed_bytes": summary.sealed_bytes,
        "chunk_count": summary.chunk_count,
    })
    .to_string())
}

/// Resolves the backup passphrase from `--passphrase-file` or `--passphrase-env` into `Redacted`.
pub(crate) fn resolve_passphrase(
    passphrase_file: Option<&Path>,
    passphrase_env: &str,
) -> Result<Redacted<String>, AppError> {
    let raw = if let Some(path) = passphrase_file {
        let content =
            std::fs::read_to_string(path).map_err(|err| AppError::Storage(Box::new(err)))?;
        content.trim_end_matches(['\r', '\n']).to_owned()
    } else {
        std::env::var(passphrase_env).map_err(|_| AppError::InvalidInput {
            message: format!(
                "missing backup passphrase: set {passphrase_env} or pass --passphrase-file"
            ),
        })?
    };

    if raw.is_empty() {
        return Err(AppError::InvalidInput {
            message: "backup passphrase must not be empty".to_owned(),
        });
    }
    Ok(Redacted::new(raw))
}
