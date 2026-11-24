//! Canonical FRB v2 error types mirroring the 17 `ErrorCode` variants (`api-design.md` §5).

use std::fmt;

use crate::backup_transfer::BackupTransferError;
use crate::e2ee::E2eeError;
use crate::secrets::SecretError;
use crate::storage::StorageError;
use crate::transport::{CoreErrorCode as TransportErrorCode, TransportError};

/// Canonical 17 error codes exposed across the `flutter_rust_bridge` v2 FFI boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoreErrorCode {
    InvalidInput,
    Unauthenticated,
    SessionRevoked,
    SessionCompromised,
    Forbidden,
    NotFound,
    Conflict,
    RateLimited,
    PayloadTooLarge,
    QuotaExceeded,
    MediaExpired,
    SyncGapExpired,
    TimelineEpochReset,
    UpgradeRequired,
    RoomCapacityReached,
    ServiceUnavailable,
    Internal,
}

impl CoreErrorCode {
    /// All 17 canonical error codes in wire enum order.
    #[cfg(test)]
    pub(crate) const ALL: [Self; 17] = [
        Self::InvalidInput,
        Self::Unauthenticated,
        Self::SessionRevoked,
        Self::SessionCompromised,
        Self::Forbidden,
        Self::NotFound,
        Self::Conflict,
        Self::RateLimited,
        Self::PayloadTooLarge,
        Self::QuotaExceeded,
        Self::MediaExpired,
        Self::SyncGapExpired,
        Self::TimelineEpochReset,
        Self::UpgradeRequired,
        Self::RoomCapacityReached,
        Self::ServiceUnavailable,
        Self::Internal,
    ];

    /// Converts from internal transport error code (`1:1`).
    #[must_use]
    pub(crate) const fn from_transport(code: TransportErrorCode) -> Self {
        match code {
            TransportErrorCode::InvalidInput => Self::InvalidInput,
            TransportErrorCode::Unauthenticated => Self::Unauthenticated,
            TransportErrorCode::SessionRevoked => Self::SessionRevoked,
            TransportErrorCode::SessionCompromised => Self::SessionCompromised,
            TransportErrorCode::Forbidden => Self::Forbidden,
            TransportErrorCode::NotFound => Self::NotFound,
            TransportErrorCode::Conflict => Self::Conflict,
            TransportErrorCode::RateLimited => Self::RateLimited,
            TransportErrorCode::PayloadTooLarge => Self::PayloadTooLarge,
            TransportErrorCode::QuotaExceeded => Self::QuotaExceeded,
            TransportErrorCode::MediaExpired => Self::MediaExpired,
            TransportErrorCode::SyncGapExpired => Self::SyncGapExpired,
            TransportErrorCode::TimelineEpochReset => Self::TimelineEpochReset,
            TransportErrorCode::UpgradeRequired => Self::UpgradeRequired,
            TransportErrorCode::RoomCapacityReached => Self::RoomCapacityReached,
            TransportErrorCode::ServiceUnavailable => Self::ServiceUnavailable,
            TransportErrorCode::Internal => Self::Internal,
        }
    }

    /// Converts to internal transport error code (`1:1`).
    #[must_use]
    pub(crate) const fn to_transport(self) -> TransportErrorCode {
        match self {
            Self::InvalidInput => TransportErrorCode::InvalidInput,
            Self::Unauthenticated => TransportErrorCode::Unauthenticated,
            Self::SessionRevoked => TransportErrorCode::SessionRevoked,
            Self::SessionCompromised => TransportErrorCode::SessionCompromised,
            Self::Forbidden => TransportErrorCode::Forbidden,
            Self::NotFound => TransportErrorCode::NotFound,
            Self::Conflict => TransportErrorCode::Conflict,
            Self::RateLimited => TransportErrorCode::RateLimited,
            Self::PayloadTooLarge => TransportErrorCode::PayloadTooLarge,
            Self::QuotaExceeded => TransportErrorCode::QuotaExceeded,
            Self::MediaExpired => TransportErrorCode::MediaExpired,
            Self::SyncGapExpired => TransportErrorCode::SyncGapExpired,
            Self::TimelineEpochReset => TransportErrorCode::TimelineEpochReset,
            Self::UpgradeRequired => TransportErrorCode::UpgradeRequired,
            Self::RoomCapacityReached => TransportErrorCode::RoomCapacityReached,
            Self::ServiceUnavailable => TransportErrorCode::ServiceUnavailable,
            Self::Internal => TransportErrorCode::Internal,
        }
    }

    /// Default retryability flag derived from `api-design.md` §5.
    #[must_use]
    pub(crate) const fn is_retryable(self) -> bool {
        self.to_transport().is_retryable()
    }

    /// Default localization hint key mapped by Flutter `L10nKeys` (`api-design.md` §5).
    #[must_use]
    pub(crate) const fn user_hint_key(self) -> &'static str {
        self.to_transport().user_hint_key()
    }
}

/// Structured, Zero-PII error crossing the `core-sdk` FRB v2 boundary (`api-design.md` §4.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreError {
    pub code: CoreErrorCode,
    pub is_retryable: bool,
    pub retry_after_ms: Option<u64>,
    pub user_hint_key: String,
}

impl CoreError {
    /// Creates a `CoreError` with canonical defaults derived from `code`.
    #[must_use]
    pub(crate) fn from_code(code: CoreErrorCode) -> Self {
        Self {
            code,
            is_retryable: code.is_retryable(),
            retry_after_ms: None,
            user_hint_key: code.user_hint_key().to_owned(),
        }
    }

    /// Creates a non-retryable `InvalidInput` error with a custom localization hint key.
    #[must_use]
    pub(crate) fn invalid_input(hint_key: impl Into<String>) -> Self {
        Self {
            code: CoreErrorCode::InvalidInput,
            is_retryable: false,
            retry_after_ms: None,
            user_hint_key: hint_key.into(),
        }
    }

    /// Error returned when any SDK operation is invoked before `init_core_sdk`.
    #[must_use]
    pub(crate) fn not_initialized() -> Self {
        Self {
            code: CoreErrorCode::ServiceUnavailable,
            is_retryable: false,
            retry_after_ms: None,
            user_hint_key: CoreErrorCode::ServiceUnavailable.user_hint_key().to_owned(),
        }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} ({})", self.code, self.user_hint_key)
    }
}

impl std::error::Error for CoreError {}

impl From<TransportError> for CoreError {
    fn from(err: TransportError) -> Self {
        Self {
            code: CoreErrorCode::from_transport(err.code()),
            is_retryable: err.is_retryable(),
            retry_after_ms: err.retry_after_ms(),
            user_hint_key: err.user_hint_key().to_owned(),
        }
    }
}

impl From<StorageError> for CoreError {
    fn from(err: StorageError) -> Self {
        match err {
            StorageError::Encryption(_) => Self {
                code: CoreErrorCode::Unauthenticated,
                is_retryable: false,
                retry_after_ms: None,
                user_hint_key: CoreErrorCode::Unauthenticated.user_hint_key().to_owned(),
            },
            other => Self::from(TransportError::from(other)),
        }
    }
}

impl From<SecretError> for CoreError {
    fn from(err: SecretError) -> Self {
        Self::from(TransportError::from(err))
    }
}

impl From<BackupTransferError> for CoreError {
    fn from(err: BackupTransferError) -> Self {
        match err {
            BackupTransferError::Storage(storage_err) => Self::from(storage_err),
            BackupTransferError::InvalidInput(_) => {
                Self::invalid_input("error.common.invalid_input")
            }
            BackupTransferError::AuthenticationFailed(_) => Self {
                code: CoreErrorCode::Unauthenticated,
                is_retryable: false,
                retry_after_ms: None,
                user_hint_key: "error.backup.invalid_passphrase".to_owned(),
            },
            BackupTransferError::IntegrityCheckFailed(_) => Self {
                code: CoreErrorCode::Conflict,
                is_retryable: false,
                retry_after_ms: None,
                user_hint_key: "error.backup.integrity_failed".to_owned(),
            },
            BackupTransferError::Interrupted(_) => Self {
                code: CoreErrorCode::ServiceUnavailable,
                is_retryable: true,
                retry_after_ms: None,
                user_hint_key: CoreErrorCode::ServiceUnavailable.user_hint_key().to_owned(),
            },
            BackupTransferError::Sqlite(_)
            | BackupTransferError::Io(_)
            | BackupTransferError::Serialization(_) => Self::from_code(CoreErrorCode::Internal),
        }
    }
}

impl From<E2eeError> for CoreError {
    fn from(err: E2eeError) -> Self {
        match err {
            E2eeError::Storage(storage_err) => Self::from(storage_err),
            E2eeError::InvalidPublicKey
            | E2eeError::InvalidPreKeySignature
            | E2eeError::UnsupportedEnvelopeVersion(_)
            | E2eeError::InvalidEnvelope(_)
            | E2eeError::FingerprintMismatch
            | E2eeError::SframeInvalidFrame(_)
            | E2eeError::SpoolInvalid(_) => Self::invalid_input("error.common.invalid_input"),
            E2eeError::EnvelopeTooLarge { .. } => Self::from_code(CoreErrorCode::PayloadTooLarge),
            E2eeError::KeyChangeUnacknowledged { .. }
            | E2eeError::SessionRequiresRekey
            | E2eeError::ReplayDetected { .. } => Self::from_code(CoreErrorCode::Conflict),
            E2eeError::PreKeyNotFound(_) | E2eeError::SenderKeyNotFound { .. } => {
                Self::from_code(CoreErrorCode::NotFound)
            }
            E2eeError::TooManySkippedKeys { .. } | E2eeError::OneTimePreKeyLimitExceeded { .. } => {
                Self::from_code(CoreErrorCode::QuotaExceeded)
            }
            E2eeError::RngFailure | E2eeError::CryptoFailure(_) | E2eeError::SpoolIo(_) => {
                Self::from_code(CoreErrorCode::Internal)
            }
        }
    }
}
