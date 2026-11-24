//! Canonical SFU error mapped 1:1 to `chat_common::error::ErrorCode` (`ADR-009`).

use thiserror::Error;
use uuid::Uuid;

use chat_common::error::{AppError, ErrorCode};

/// SFU domain and runtime error type.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SfuError {
    #[error("invalid SFU input: {message}")]
    InvalidInput { message: String },

    #[error("unauthorized SFU access: {reason}")]
    Unauthorized { reason: &'static str },

    #[error("forbidden SFU operation: {reason}")]
    Forbidden { reason: &'static str },

    #[error("SFU room not found: {room_id}")]
    RoomNotFound { room_id: String },

    #[error("SFU producer {producer_id} not found in room {room_id}")]
    ProducerNotFound { room_id: String, producer_id: Uuid },

    #[error("SFU room capacity reached ({max_participants} participants): {room_id}")]
    RoomCapacityReached {
        room_id: String,
        max_participants: u16,
    },

    #[error("SFU node max rooms reached ({max_rooms})")]
    MaxRoomsReached { max_rooms: usize },

    #[error("participant was kicked from room {room_id}")]
    PeerKicked { room_id: String, user_id: Uuid },

    #[error("participant not found in room {room_id}")]
    PeerNotFound { room_id: String, user_id: Uuid },

    #[error("SFU backend unavailable: {reason}")]
    BackendUnavailable { reason: String },

    #[error("SFU internal error: {message}")]
    Internal { message: String },
}

impl SfuError {
    /// Maps this SFU error to a stable cross-layer `ErrorCode`.
    #[must_use]
    pub const fn error_code(&self) -> ErrorCode {
        match self {
            Self::InvalidInput { .. } => ErrorCode::InvalidInput,
            Self::Unauthorized { .. } => ErrorCode::Unauthenticated,
            Self::RoomNotFound { .. }
            | Self::ProducerNotFound { .. }
            | Self::PeerNotFound { .. } => ErrorCode::NotFound,
            Self::RoomCapacityReached { .. } | Self::MaxRoomsReached { .. } => {
                ErrorCode::RoomCapacityReached
            }
            Self::Forbidden { .. } | Self::PeerKicked { .. } => ErrorCode::Forbidden,
            Self::BackendUnavailable { .. } => ErrorCode::ServiceUnavailable,
            Self::Internal { .. } => ErrorCode::Internal,
        }
    }
}

impl From<SfuError> for AppError {
    fn from(err: SfuError) -> Self {
        match err {
            SfuError::InvalidInput { message } => Self::InvalidInput { message },
            SfuError::Unauthorized { .. } => Self::Auth {
                code: ErrorCode::Unauthenticated,
            },
            SfuError::RoomNotFound { .. }
            | SfuError::ProducerNotFound { .. }
            | SfuError::PeerNotFound { .. } => Self::NotFound,
            SfuError::RoomCapacityReached { .. } | SfuError::MaxRoomsReached { .. } => {
                Self::RoomCapacityReached
            }
            SfuError::Forbidden { .. } | SfuError::PeerKicked { .. } => Self::Forbidden,
            SfuError::BackendUnavailable { .. } => Self::ExternalUnavailable {
                service: "sfu_node",
            },
            SfuError::Internal { message } => {
                Self::Internal(Box::new(SfuError::Internal { message }))
            }
        }
    }
}
