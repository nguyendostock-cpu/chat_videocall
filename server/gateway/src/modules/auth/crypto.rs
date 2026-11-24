//! Argon2id password hashing (Semaphore-bounded) and CSPRNG SHA-256 token generation (`ADR-001`).

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier as _};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::rand::{SecureRandom as _, SystemRandom};
use sha2::{Digest as _, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use zeroize::Zeroize;

use chat_common::error::AppError;
use chat_common::security::Redacted;

use super::types::{ARGON2_M_COST_KIB, ARGON2_P_COST, ARGON2_T_COST};

static DUMMY_ARGON2_HASH: OnceLock<String> = OnceLock::new();

/// Generates a 256-bit OS CSPRNG URL-safe token alongside its raw SHA-256 digest (`SEC-G2-L02`).
pub(crate) fn generate_csprng_token() -> (Redacted<String>, Vec<u8>) {
    let mut raw_bytes = [0_u8; 32];
    if SystemRandom::new().fill(&mut raw_bytes).is_err() {
        raw_bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        raw_bytes[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    }
    let encoded = URL_SAFE_NO_PAD.encode(raw_bytes);
    raw_bytes.zeroize();
    let digest = Sha256::digest(encoded.as_bytes()).to_vec();
    (Redacted::new(encoded), digest)
}

/// Computes the raw SHA-256 digest of a bearer/reset/refresh token string.
pub(crate) fn hash_token_sha256(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Acquires an Argon2id concurrency permit with bounded wait timeout.
pub(crate) async fn acquire_argon2_permit(
    semaphore: &Arc<Semaphore>,
    acquire_timeout: Duration,
) -> Result<OwnedSemaphorePermit, AppError> {
    let sem = Arc::clone(semaphore);
    if acquire_timeout.is_zero() {
        sem.try_acquire_owned()
            .map_err(|_| AppError::ExternalUnavailable {
                service: "argon2_semaphore",
            })
    } else {
        tokio::time::timeout(acquire_timeout, sem.acquire_owned())
            .await
            .map_err(|_| AppError::ExternalUnavailable {
                service: "argon2_semaphore",
            })?
            .map_err(|_| AppError::ExternalUnavailable {
                service: "argon2_semaphore",
            })
    }
}

/// Hashes a password on Tokio's blocking pool while holding an Argon2id semaphore permit.
pub(crate) async fn hash_password_blocking(
    semaphore: &Arc<Semaphore>,
    acquire_timeout: Duration,
    password: Redacted<String>,
) -> Result<String, AppError> {
    let permit = acquire_argon2_permit(semaphore, acquire_timeout).await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        hash_password_sync(password.expose())
    })
    .await
    .map_err(|err| AppError::Internal(Box::new(err)))?
}

/// Verifies a password against a PHC hash on Tokio's blocking pool under the Argon2id semaphore.
pub(crate) async fn verify_password_blocking(
    semaphore: &Arc<Semaphore>,
    acquire_timeout: Duration,
    password: Redacted<String>,
    phc_hash: String,
) -> Result<bool, AppError> {
    let permit = acquire_argon2_permit(semaphore, acquire_timeout).await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        verify_password_sync(password.expose(), &phc_hash)
    })
    .await
    .map_err(|err| AppError::Internal(Box::new(err)))?
}

/// Runs a dummy Argon2id verification so unknown usernames match real login latency.
pub(crate) async fn dummy_verify_timing_safe(
    semaphore: &Arc<Semaphore>,
    acquire_timeout: Duration,
    password: Redacted<String>,
) -> Result<(), AppError> {
    let dummy_hash = get_or_init_dummy_hash()?;
    let _ = verify_password_blocking(semaphore, acquire_timeout, password, dummy_hash).await?;
    Ok(())
}

/// Synchronous Argon2id PHC hash helper (used on blocking worker threads and unit tests).
pub(crate) fn hash_password_sync(password: &str) -> Result<String, AppError> {
    let argon2 = argon2_instance()?;
    let hash = argon2
        .hash_password(password.as_bytes())
        .map_err(|err| AppError::Internal(Box::new(err)))?;
    Ok(hash.to_string())
}

/// Synchronous Argon2id verification helper.
pub(crate) fn verify_password_sync(password: &str, phc_hash: &str) -> Result<bool, AppError> {
    let parsed = PasswordHash::new(phc_hash).map_err(|err| AppError::Internal(Box::new(err)))?;
    let argon2 = argon2_instance()?;
    Ok(argon2.verify_password(password.as_bytes(), &parsed).is_ok())
}

fn argon2_instance() -> Result<Argon2<'static>, AppError> {
    let params = Params::new(ARGON2_M_COST_KIB, ARGON2_T_COST, ARGON2_P_COST, None)
        .map_err(|err| AppError::Internal(Box::new(err)))?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

fn get_or_init_dummy_hash() -> Result<String, AppError> {
    if let Some(existing) = DUMMY_ARGON2_HASH.get() {
        return Ok(existing.clone());
    }
    let generated = hash_password_sync("dummy-timing-safe-password-placeholder")?;
    Ok(DUMMY_ARGON2_HASH.get_or_init(|| generated).clone())
}
