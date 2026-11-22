//! Network transport layer: WSS (`rustls`), HTTP/2 (`reqwest`), backoff & ACK batching.

pub mod ack_batcher;
pub mod backoff;
pub mod http_client;
pub mod ws_client;

use std::fmt;

use chat_proto::v1 as proto;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::secrets::SecretError;
use crate::storage::StorageError;

pub use ack_batcher::{
    AsyncReadAckBatcher, DEFAULT_BATCH_WINDOW_MS, MAX_BATCH_WINDOW_MS, MIN_BATCH_WINDOW_MS,
    ReadAckBatcher,
};
pub use backoff::{
    BackoffConfig, DEFAULT_INITIAL_BACKOFF, DEFAULT_JITTER_RATIO, DEFAULT_MAX_BACKOFF,
    ExponentialBackoff, compute_drain_reconnect_delay_ms,
    compute_drain_reconnect_delay_with_sample,
};
pub use http_client::{
    AddMembersRequest, AuthConfigResponse, AuthSessionResponse, BlockUserRequest,
    BlockedUserResponse, BlockedUsersResponse, ChangePasswordRequest, CompleteMediaResponse,
    ConversationDetailResponse, ConversationMemberResponse, ConversationSummaryResponse,
    CreateConversationRequest, CreateInviteRequest, DeviceInfoResponse, DeviceListResponse,
    ForgotPasswordRequest, HttpClient, HttpClientConfig, InviteResponse, ListConversationsResponse,
    LoginRequest, MediaDownloadUrlResponse, MediaUsageScope, PresignMediaUploadRequest,
    PresignMediaUploadResponse, RedeemInviteResponse, RefreshTokenRequest, RefreshTokenResponse,
    RegisterRequest, ResetPasswordRequest, SearchUsersResponse, UpdateConversationRequest,
    UpdateMemberRoleRequest, UpdateMyProfileRequest, UpdatePushTokensRequest, UserProfileResponse,
};
pub use ws_client::{
    CURRENT_PROTOCOL_VERSION, DecodedEnvelope, MAX_DECOMPRESSED_BYTES, MAX_WS_FRAME_BYTES,
    WsClientConfig, WsClientHandle, WsPushEvent, WsTransport, ZSTD_COMPRESS_THRESHOLD_BYTES,
    ZSTD_COMPRESSION_LEVEL, decode_envelope, decode_envelope_async, decompress_zstd_bounded,
    encode_envelope, encode_envelope_async,
};

/// Canonical 17 error codes mapped 1:1 with `chat_proto::v1::ErrorCode` and `api-design.md` §5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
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
    /// Complete array of all 17 canonical error codes in wire enum order (`1..=17`).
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

    /// Canonical `SCREAMING_SNAKE_CASE` wire string for HTTP JSON and `outbox_queue.last_error_code`.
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

    /// Parses a `SCREAMING_SNAKE_CASE` error code string returned by REST JSON responses.
    #[must_use]
    pub fn from_str_code(raw: &str) -> Option<Self> {
        match raw {
            "INVALID_INPUT" => Some(Self::InvalidInput),
            "UNAUTHENTICATED" => Some(Self::Unauthenticated),
            "SESSION_REVOKED" => Some(Self::SessionRevoked),
            "SESSION_COMPROMISED" => Some(Self::SessionCompromised),
            "FORBIDDEN" => Some(Self::Forbidden),
            "NOT_FOUND" => Some(Self::NotFound),
            "CONFLICT" => Some(Self::Conflict),
            "RATE_LIMITED" => Some(Self::RateLimited),
            "PAYLOAD_TOO_LARGE" => Some(Self::PayloadTooLarge),
            "QUOTA_EXCEEDED" | "MEDIA_QUOTA_EXCEEDED" => Some(Self::QuotaExceeded),
            "MEDIA_EXPIRED" => Some(Self::MediaExpired),
            "SYNC_GAP_EXPIRED" => Some(Self::SyncGapExpired),
            "TIMELINE_EPOCH_RESET" => Some(Self::TimelineEpochReset),
            "UPGRADE_REQUIRED" => Some(Self::UpgradeRequired),
            "ROOM_CAPACITY_REACHED" => Some(Self::RoomCapacityReached),
            "SERVICE_UNAVAILABLE" => Some(Self::ServiceUnavailable),
            "INTERNAL" => Some(Self::Internal),
            _ => None,
        }
    }

    /// Maps an HTTP status code when the response body lacks a structured `error_code`.
    #[must_use]
    pub const fn from_http_status(status: u16) -> Self {
        match status {
            400 => Self::InvalidInput,
            401 => Self::Unauthenticated,
            403 => Self::Forbidden,
            404 => Self::NotFound,
            409 => Self::Conflict,
            410 => Self::MediaExpired,
            413 => Self::PayloadTooLarge,
            426 => Self::UpgradeRequired,
            429 => Self::RateLimited,
            503 => Self::ServiceUnavailable,
            _ => Self::Internal,
        }
    }

    /// Whether the client may automatically retry this failure class (`api-design.md` §5).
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

    /// Default i18n hint key mapped by Flutter `L10nKeys` (`api-design.md` §5).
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

    /// Converts from a raw Protobuf `i32` enum value.
    #[must_use]
    pub fn from_proto_i32(value: i32) -> Self {
        proto::ErrorCode::try_from(value).map_or(Self::Internal, Self::from_proto)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TransportErrorInner {
    code: CoreErrorCode,
    is_retryable: bool,
    retry_after_ms: Option<u64>,
    user_hint_key: String,
    detail: String,
}

/// Compact boxed error type (`<= 128` bytes per `clippy.toml`) shared across `transport`, `sync`,
/// and `media`, ready for 1:1 mapping into FRB v2 `CoreError` in `WP-10`.
#[derive(Clone, PartialEq, Eq, Error)]
#[error("[{code}] {detail}", code = self.inner.code.as_str(), detail = self.inner.detail)]
pub struct TransportError {
    inner: Box<TransportErrorInner>,
}

impl fmt::Debug for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransportError")
            .field("code", &self.inner.code)
            .field("is_retryable", &self.inner.is_retryable)
            .field("retry_after_ms", &self.inner.retry_after_ms)
            .field("user_hint_key", &self.inner.user_hint_key)
            .field("detail", &self.inner.detail)
            .finish()
    }
}

impl TransportError {
    /// Creates a new structured error with canonical defaults derived from `code`.
    #[must_use]
    pub fn new(code: CoreErrorCode, detail: impl Into<String>) -> Self {
        Self {
            inner: Box::new(TransportErrorInner {
                code,
                is_retryable: code.is_retryable(),
                retry_after_ms: None,
                user_hint_key: code.user_hint_key().to_owned(),
                detail: detail.into(),
            }),
        }
    }

    /// Creates an error with an explicit `user_hint_key` override (e.g. Image Bomb guard).
    #[must_use]
    pub fn with_hint(
        code: CoreErrorCode,
        user_hint_key: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            inner: Box::new(TransportErrorInner {
                code,
                is_retryable: code.is_retryable(),
                retry_after_ms: None,
                user_hint_key: user_hint_key.into(),
                detail: detail.into(),
            }),
        }
    }

    /// Overrides the retryability flag on this error.
    #[must_use]
    pub fn with_retryable(mut self, is_retryable: bool) -> Self {
        self.inner.is_retryable = is_retryable;
        self
    }

    /// Attaches a server-provided retry delay in milliseconds.
    #[must_use]
    pub fn with_retry_after_ms(mut self, retry_after_ms: Option<u64>) -> Self {
        self.inner.retry_after_ms = retry_after_ms;
        self
    }

    /// Builds a `TransportError` from a Protobuf `ErrorFrame`.
    #[must_use]
    pub fn from_error_frame(frame: &proto::ErrorFrame) -> Self {
        let code = CoreErrorCode::from_proto_i32(frame.code);
        let retry_after = (frame.retry_after_ms > 0).then_some(frame.retry_after_ms);
        Self::new(code, frame.message.clone())
            .with_retryable(frame.is_retryable)
            .with_retry_after_ms(retry_after)
    }

    /// Convenience constructor for image dimension bomb rejections (`HRK-G2-01`).
    #[must_use]
    pub fn image_dimensions_exceeded(detail: impl Into<String>) -> Self {
        Self::with_hint(
            CoreErrorCode::InvalidInput,
            "error.media.image_dimensions_exceeded",
            detail,
        )
        .with_retryable(false)
    }

    /// Returns the canonical [`CoreErrorCode`].
    #[must_use]
    pub fn code(&self) -> CoreErrorCode {
        self.inner.code
    }

    /// Returns whether the caller may retry this operation.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        self.inner.is_retryable
    }

    /// Optional backoff duration requested by the server.
    #[must_use]
    pub fn retry_after_ms(&self) -> Option<u64> {
        self.inner.retry_after_ms
    }

    /// Localization hint key for Flutter UI (`api-design.md` §5).
    #[must_use]
    pub fn user_hint_key(&self) -> &str {
        &self.inner.user_hint_key
    }

    /// Safe non-PII diagnostic detail.
    #[must_use]
    pub fn detail(&self) -> &str {
        &self.inner.detail
    }
}

impl From<StorageError> for TransportError {
    fn from(err: StorageError) -> Self {
        match err {
            StorageError::InvalidInput(msg) => Self::new(CoreErrorCode::InvalidInput, msg),
            other => Self::new(CoreErrorCode::Internal, other.to_string()),
        }
    }
}

impl From<SecretError> for TransportError {
    fn from(err: SecretError) -> Self {
        match err {
            SecretError::InvalidKey(msg) => Self::new(CoreErrorCode::InvalidInput, msg),
            other => Self::new(CoreErrorCode::Internal, other.to_string()),
        }
    }
}

/// WebSocket connection lifecycle state emitted to Flutter UI (`api-design.md` §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Connected,
    Offline,
    Draining,
}

/// Deterministic timeline marker categories persisted with `seq_sub_order = 1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineMarkerKind {
    SyncGapExpired,
    EpochReset,
}

/// Streaming media transfer phase reported to UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaTransferState {
    InProgress,
    Completed,
    Failed,
}

/// Domain events emitted by `transport/`, `sync/`, and `media/` for `WP-10` to forward onto
/// FRB v2 `StreamSink<CoreEvent>` (`api-design.md` §4.2).
#[derive(Debug, Clone, PartialEq)]
pub enum SdkEvent {
    ConnectionStateChanged {
        state: ConnectionState,
    },
    ForceLoggedOut {
        code: CoreErrorCode,
        user_hint_key: String,
    },
    ConversationUpserted {
        conversation_id: String,
    },
    ConversationRemoved {
        conversation_id: String,
    },
    ConversationMembersChanged {
        conversation_id: String,
    },
    MessageUpserted {
        conversation_id: String,
        client_msg_id: String,
        server_msg_id: Option<String>,
        seq_id: Option<u64>,
        send_status: String,
    },
    MessageRevoked {
        conversation_id: String,
        server_msg_id: String,
    },
    TimelineMarkerInserted {
        conversation_id: String,
        kind: TimelineMarkerKind,
    },
    ReadReceiptUpdated {
        conversation_id: String,
        user_id: String,
        last_read_seq_id: u64,
    },
    MediaTransferProgress {
        media_id: String,
        transferred_bytes: u64,
        total_bytes: u64,
        state: MediaTransferState,
        local_path: Option<String>,
    },
    UserBlockSynced {
        blocked_user_id: String,
        is_blocked: bool,
        updated_at_ms: i64,
    },
    TypingReceived {
        conversation_id: String,
        user_id: String,
        is_typing: bool,
    },
    ServerDraining {
        reconnect_delay_ms: u64,
        reason: String,
    },
    CallSignalPayload {
        payload: Box<proto::WirePayload>,
    },
}

#[cfg(test)]
mod tests {
    use super::{CoreErrorCode, TransportError};

    #[test]
    fn all_17_core_error_codes_roundtrip_with_proto_and_str() {
        // Arrange & Act & Assert
        assert_eq!(CoreErrorCode::ALL.len(), 17);
        for (idx, code) in CoreErrorCode::ALL.iter().copied().enumerate() {
            let wire = code.to_proto();
            assert_eq!(wire as usize, idx + 1);
            assert_eq!(CoreErrorCode::from_proto(wire), code);
            assert_eq!(CoreErrorCode::from_str_code(code.as_str()), Some(code));
            assert!(!code.user_hint_key().is_empty());
        }
    }

    #[test]
    fn transport_error_stays_compact_within_clippy_large_error_limit() {
        // Arrange & Act
        let size = std::mem::size_of::<TransportError>();

        // Assert
        assert!(
            size <= 128,
            "TransportError ({size} bytes) must stay <= 128 bytes"
        );
    }
}
