//! Unified cross-layer `ErrorCode` (17 codes) and `AppError` (`coding-standards.md` §4, `api-design.md` §5).

use chat_proto::v1 as proto;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Stable error codes mapped 1:1 across Backend REST JSON, Protobuf `ErrorFrame` and FRB v2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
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

impl ErrorCode {
    /// Complete array of all 17 canonical error codes.
    pub const ALL: [Self; 17] = [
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

    /// Canonical `SCREAMING_SNAKE_CASE` string for JSON API responses.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "INVALID_INPUT",
            Self::Unauthenticated => "UNAUTHENTICATED",
            Self::SessionRevoked => "SESSION_REVOKED",
            Self::SessionCompromised => "SESSION_COMPROMISED",
            Self::Forbidden => "FORBIDDEN",
            Self::NotFound => "NOT_FOUND",
            Self::Conflict => "CONFLICT",
            Self::RateLimited => "RATE_LIMITED",
            Self::PayloadTooLarge => "PAYLOAD_TOO_LARGE",
            Self::QuotaExceeded => "QUOTA_EXCEEDED",
            Self::MediaExpired => "MEDIA_EXPIRED",
            Self::SyncGapExpired => "SYNC_GAP_EXPIRED",
            Self::TimelineEpochReset => "TIMELINE_EPOCH_RESET",
            Self::UpgradeRequired => "UPGRADE_REQUIRED",
            Self::RoomCapacityReached => "ROOM_CAPACITY_REACHED",
            Self::ServiceUnavailable => "SERVICE_UNAVAILABLE",
            Self::Internal => "INTERNAL",
        }
    }

    /// Standard HTTP status code (`api-design.md` §5).
    #[must_use]
    pub const fn http_status(self) -> StatusCode {
        match self {
            Self::InvalidInput => StatusCode::BAD_REQUEST,
            Self::Unauthenticated | Self::SessionRevoked | Self::SessionCompromised => {
                StatusCode::UNAUTHORIZED
            }
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Conflict
            | Self::SyncGapExpired
            | Self::TimelineEpochReset
            | Self::RoomCapacityReached => StatusCode::CONFLICT,
            Self::RateLimited | Self::QuotaExceeded => StatusCode::TOO_MANY_REQUESTS,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::MediaExpired => StatusCode::GONE,
            Self::UpgradeRequired => StatusCode::UPGRADE_REQUIRED,
            Self::ServiceUnavailable => StatusCode::SERVICE_UNAVAILABLE,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// Whether clients may automatically retry this failure class.
    #[must_use]
    pub const fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::Unauthenticated
                | Self::RateLimited
                | Self::SyncGapExpired
                | Self::TimelineEpochReset
                | Self::ServiceUnavailable
                | Self::Internal
        )
    }

    /// Default i18n localization hint key for Flutter UI (`api-design.md` §5).
    #[must_use]
    pub const fn user_hint_key(self) -> &'static str {
        match self {
            Self::InvalidInput => "error.common.invalid_input",
            Self::Unauthenticated => "error.auth.unauthenticated",
            Self::SessionRevoked => "error.auth.session_revoked",
            Self::SessionCompromised => "error.auth.session_compromised",
            Self::Forbidden => "error.auth.forbidden",
            Self::NotFound => "error.common.not_found",
            Self::Conflict => "error.common.conflict",
            Self::RateLimited => "error.common.rate_limited",
            Self::PayloadTooLarge => "error.media.payload_too_large",
            Self::QuotaExceeded => "error.media.daily_quota_exceeded",
            Self::MediaExpired => "error.media.expired",
            Self::SyncGapExpired => "info.sync.gap_expired",
            Self::TimelineEpochReset => "info.sync.epoch_reset",
            Self::UpgradeRequired => "error.app.upgrade_required",
            Self::RoomCapacityReached => "error.call.room_capacity_reached",
            Self::ServiceUnavailable => "error.common.service_unavailable",
            Self::Internal => "error.common.internal",
        }
    }

    /// Converts to the Protobuf `chat.v1.ErrorCode` wire enum.
    #[must_use]
    pub const fn to_proto(self) -> proto::ErrorCode {
        match self {
            Self::InvalidInput => proto::ErrorCode::InvalidInput,
            Self::Unauthenticated => proto::ErrorCode::Unauthenticated,
            Self::SessionRevoked => proto::ErrorCode::SessionRevoked,
            Self::SessionCompromised => proto::ErrorCode::SessionCompromised,
            Self::Forbidden => proto::ErrorCode::Forbidden,
            Self::NotFound => proto::ErrorCode::NotFound,
            Self::Conflict => proto::ErrorCode::Conflict,
            Self::RateLimited => proto::ErrorCode::RateLimited,
            Self::PayloadTooLarge => proto::ErrorCode::PayloadTooLarge,
            Self::QuotaExceeded => proto::ErrorCode::QuotaExceeded,
            Self::MediaExpired => proto::ErrorCode::MediaExpired,
            Self::SyncGapExpired => proto::ErrorCode::SyncGapExpired,
            Self::TimelineEpochReset => proto::ErrorCode::TimelineEpochReset,
            Self::UpgradeRequired => proto::ErrorCode::UpgradeRequired,
            Self::RoomCapacityReached => proto::ErrorCode::RoomCapacityReached,
            Self::ServiceUnavailable => proto::ErrorCode::ServiceUnavailable,
            Self::Internal => proto::ErrorCode::Internal,
        }
    }

    /// Converts from a Protobuf `chat.v1.ErrorCode` wire enum.
    #[must_use]
    pub const fn from_proto(code: proto::ErrorCode) -> Self {
        match code {
            proto::ErrorCode::InvalidInput => Self::InvalidInput,
            proto::ErrorCode::Unauthenticated => Self::Unauthenticated,
            proto::ErrorCode::SessionRevoked => Self::SessionRevoked,
            proto::ErrorCode::SessionCompromised => Self::SessionCompromised,
            proto::ErrorCode::Forbidden => Self::Forbidden,
            proto::ErrorCode::NotFound => Self::NotFound,
            proto::ErrorCode::Conflict => Self::Conflict,
            proto::ErrorCode::RateLimited => Self::RateLimited,
            proto::ErrorCode::PayloadTooLarge => Self::PayloadTooLarge,
            proto::ErrorCode::QuotaExceeded => Self::QuotaExceeded,
            proto::ErrorCode::MediaExpired => Self::MediaExpired,
            proto::ErrorCode::SyncGapExpired => Self::SyncGapExpired,
            proto::ErrorCode::TimelineEpochReset => Self::TimelineEpochReset,
            proto::ErrorCode::UpgradeRequired => Self::UpgradeRequired,
            proto::ErrorCode::RoomCapacityReached => Self::RoomCapacityReached,
            proto::ErrorCode::ServiceUnavailable => Self::ServiceUnavailable,
            proto::ErrorCode::Unspecified | proto::ErrorCode::Internal => Self::Internal,
        }
    }
}

/// Unified JSON error payload returned by all REST endpoints (`api-design.md` §3.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub error_code: ErrorCode,
    pub message: String,
    pub request_id: String,
    pub retry_after_secs: Option<u64>,
}

/// Application error type used across backend crates (`coding-standards.md` §4.1).
#[derive(Debug, Error)]
pub enum AppError {
    #[error("invalid input: {message}")]
    InvalidInput { message: String },

    #[error("authentication failed: {code:?}")]
    Auth { code: ErrorCode },

    #[error("forbidden")]
    Forbidden,

    #[error("resource not found")]
    NotFound,

    #[error("conflict: {message}")]
    Conflict { message: String },

    #[error("rate limited, retry after {retry_after_secs}s")]
    RateLimited { retry_after_secs: u64 },

    #[error("payload too large: {message}")]
    PayloadTooLarge { message: String },

    #[error("quota exceeded")]
    QuotaExceeded,

    #[error("media expired")]
    MediaExpired,

    #[error("upgrade required")]
    UpgradeRequired,

    #[error("room capacity reached")]
    RoomCapacityReached,

    #[error("storage or database error")]
    Storage(#[source] Box<dyn std::error::Error + Send + Sync>),

    #[error("external dependency unavailable: {service}")]
    ExternalUnavailable { service: &'static str },

    #[error("internal error")]
    Internal(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl AppError {
    /// Maps this error to one of the 17 canonical `ErrorCode`s.
    #[must_use]
    pub const fn error_code(&self) -> ErrorCode {
        match self {
            Self::InvalidInput { .. } => ErrorCode::InvalidInput,
            Self::Auth { code } => *code,
            Self::Forbidden => ErrorCode::Forbidden,
            Self::NotFound => ErrorCode::NotFound,
            Self::Conflict { .. } => ErrorCode::Conflict,
            Self::RateLimited { .. } => ErrorCode::RateLimited,
            Self::PayloadTooLarge { .. } => ErrorCode::PayloadTooLarge,
            Self::QuotaExceeded => ErrorCode::QuotaExceeded,
            Self::MediaExpired => ErrorCode::MediaExpired,
            Self::UpgradeRequired => ErrorCode::UpgradeRequired,
            Self::RoomCapacityReached => ErrorCode::RoomCapacityReached,
            Self::ExternalUnavailable { .. } => ErrorCode::ServiceUnavailable,
            Self::Storage(_) | Self::Internal(_) => ErrorCode::Internal,
        }
    }

    /// HTTP status code associated with this error.
    #[must_use]
    pub const fn http_status(&self) -> StatusCode {
        self.error_code().http_status()
    }

    /// Optional retry delay in seconds (present for `RateLimited`).
    #[must_use]
    pub const fn retry_after_secs(&self) -> Option<u64> {
        match self {
            Self::RateLimited { retry_after_secs } => Some(*retry_after_secs),
            _ => None,
        }
    }

    /// Safe client-facing message that never leaks SQL queries, secrets or stack traces.
    #[must_use]
    pub fn client_message(&self) -> String {
        match self {
            Self::InvalidInput { message }
            | Self::Conflict { message }
            | Self::PayloadTooLarge { message } => message.clone(),
            Self::Auth { code } => match code {
                ErrorCode::SessionRevoked => "Device session has been revoked".to_owned(),
                ErrorCode::SessionCompromised => {
                    "Session compromised; please sign in again".to_owned()
                }
                _ => "Authentication required".to_owned(),
            },
            Self::Forbidden => "Access denied".to_owned(),
            Self::NotFound => "Resource not found".to_owned(),
            Self::RateLimited { retry_after_secs } => {
                format!("Rate limit exceeded; retry after {retry_after_secs}s")
            }
            Self::QuotaExceeded => "Daily media upload quota exceeded".to_owned(),
            Self::MediaExpired => "Media object has expired".to_owned(),
            Self::UpgradeRequired => "Client protocol version upgrade required".to_owned(),
            Self::RoomCapacityReached => "Call room capacity reached".to_owned(),
            Self::ExternalUnavailable { .. } => "Service temporarily unavailable".to_owned(),
            Self::Storage(_) | Self::Internal(_) => "Internal server error".to_owned(),
        }
    }

    /// Serializes into the standard REST JSON error envelope.
    #[must_use]
    pub fn to_error_response(&self, request_id: impl Into<String>) -> ErrorResponse {
        ErrorResponse {
            error_code: self.error_code(),
            message: self.client_message(),
            request_id: request_id.into(),
            retry_after_secs: self.retry_after_secs(),
        }
    }

    /// Converts into a Protobuf `ErrorFrame` for Binary WebSocket responses.
    #[must_use]
    pub fn to_proto_error_frame(&self) -> proto::ErrorFrame {
        let code = self.error_code();
        proto::ErrorFrame {
            code: code.to_proto() as i32,
            message: self.client_message(),
            retry_after_ms: self
                .retry_after_secs()
                .map_or(0, |secs| secs.saturating_mul(1_000)),
            is_retryable: code.is_retryable(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use http::StatusCode;

    use super::{AppError, ErrorCode};

    #[test]
    fn all_17_error_codes_roundtrip_with_proto_and_have_hint_keys() {
        // Arrange & Act & Assert
        assert_eq!(ErrorCode::ALL.len(), 17);
        for (idx, code) in ErrorCode::ALL.iter().copied().enumerate() {
            let wire = code.to_proto();
            assert_eq!(wire as usize, idx + 1);
            assert_eq!(ErrorCode::from_proto(wire), code);
            assert!(!code.as_str().is_empty());
            assert!(!code.user_hint_key().is_empty());
        }
    }

    #[test]
    fn app_error_never_leaks_internal_storage_details_to_client() {
        // Arrange
        let err = AppError::Storage(Box::new(io::Error::other(
            "SELECT password_hash FROM users WHERE email = 'secret@example.com'",
        )));

        // Act
        let resp = err.to_error_response("req-123");
        let frame = err.to_proto_error_frame();

        // Assert
        assert_eq!(err.http_status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(resp.error_code, ErrorCode::Internal);
        assert!(!resp.message.contains("SELECT"));
        assert!(!resp.message.contains("secret@example.com"));
        assert!(!frame.message.contains("SELECT"));
        assert!(frame.is_retryable);
    }

    #[test]
    fn rate_limited_maps_status_429_and_retry_after() {
        // Arrange
        let err = AppError::RateLimited {
            retry_after_secs: 12,
        };

        // Act
        let resp = err.to_error_response("req-429");
        let frame = err.to_proto_error_frame();

        // Assert
        assert_eq!(err.http_status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(resp.retry_after_secs, Some(12));
        assert_eq!(frame.retry_after_ms, 12_000);
        assert!(frame.is_retryable);
    }

    #[test]
    fn media_expired_and_session_revoked_map_expected_statuses() {
        // Arrange
        let media = AppError::MediaExpired;
        let revoked = AppError::Auth {
            code: ErrorCode::SessionRevoked,
        };

        // Act & Assert
        assert_eq!(media.http_status(), StatusCode::GONE);
        assert_eq!(media.error_code().as_str(), "MEDIA_EXPIRED");
        assert_eq!(revoked.http_status(), StatusCode::UNAUTHORIZED);
        assert_eq!(revoked.error_code().as_str(), "SESSION_REVOKED");
    }
}
