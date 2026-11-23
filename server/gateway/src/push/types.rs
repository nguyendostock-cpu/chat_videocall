//! Validated Zero-PII domain types for `APNs` `PushKit`/Alert and `FCM` High-Priority push
//! dispatch (`WP-15`, `US-006`, `US-021`, `US-022`).

use std::fmt;

use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::security::Redacted;
use chat_proto::v1 as proto;

/// Maximum caller or sender display name length carried in Zero-PII push metadata.
pub const MAX_CALLER_DISPLAY_NAME_CHARS: usize = 64;
/// Maximum `call_id` length accepted in push dispatch requests.
pub(super) const MAX_PUSH_CALL_ID_CHARS: usize = 128;

/// Client OS platform matching `chk_user_devices_platform` in `user_devices`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DevicePlatform {
    Windows,
    Macos,
    Linux,
    Android,
    Ios,
}

impl DevicePlatform {
    /// Parses a canonical `user_devices.platform` string.
    pub fn from_db_str(raw: &str) -> Result<Self, AppError> {
        match raw {
            "WINDOWS" => Ok(Self::Windows),
            "MACOS" => Ok(Self::Macos),
            "LINUX" => Ok(Self::Linux),
            "ANDROID" => Ok(Self::Android),
            "IOS" => Ok(Self::Ios),
            _ => Err(AppError::InvalidInput {
                message: format!("unsupported device platform: {raw}"),
            }),
        }
    }

    /// Canonical database string (`WINDOWS` | `MACOS` | `LINUX` | `ANDROID` | `IOS`).
    #[must_use]
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Windows => "WINDOWS",
            Self::Macos => "MACOS",
            Self::Linux => "LINUX",
            Self::Android => "ANDROID",
            Self::Ios => "IOS",
        }
    }
}

/// Push delivery provider protected by its dedicated external circuit breaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PushProvider {
    /// iOS Apple `PushKit` `VoIP` push (`apns-push-type: voip`).
    ApnsVoip,
    /// iOS Apple standard alert push (`apns-push-type: alert`).
    ApnsAlert,
    /// Android Firebase Cloud Messaging High-Priority data push.
    FcmData,
}

impl PushProvider {
    /// Low-cardinality provider label safe for metrics and Zero-PII structured logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApnsVoip => "apns_voip",
            Self::ApnsAlert => "apns_alert",
            Self::FcmData => "fcm_data",
        }
    }
}

/// Registered active device capable of receiving push notifications (tokens redacted in `Debug`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushDeviceTarget {
    pub device_id: Uuid,
    pub user_id: Uuid,
    pub platform: DevicePlatform,
    pub push_token: Option<Redacted<String>>,
    pub voip_push_token: Option<Redacted<String>>,
}

/// Media type advertised in Zero-PII incoming call push payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallPushMediaKind {
    Audio,
    Video,
}

impl CallPushMediaKind {
    /// Canonical wire string embedded in `PushKit`/`FCM` JSON payloads.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Audio => "AUDIO",
            Self::Video => "VIDEO",
        }
    }

    /// Converts from Protobuf [`proto::CallMediaKind`].
    pub fn from_proto(kind: proto::CallMediaKind) -> Result<Self, AppError> {
        match kind {
            proto::CallMediaKind::Audio => Ok(Self::Audio),
            proto::CallMediaKind::Video => Ok(Self::Video),
            proto::CallMediaKind::Unspecified => Err(AppError::InvalidInput {
                message: "call media_kind must be AUDIO or VIDEO".to_owned(),
            }),
        }
    }
}

/// Zero-PII incoming 1-1 call notification request (`PushKit` / `FCM` High-Priority Data).
///
/// Strictly excludes raw SDP offers, ICE candidates, and chat message content.
#[derive(Clone, PartialEq, Eq)]
pub struct IncomingCallPushRequest {
    pub call_id: String,
    pub conversation_id: Uuid,
    pub caller_user_id: Uuid,
    pub caller_display_name: String,
    pub recipient_user_id: Uuid,
    pub media_kind: CallPushMediaKind,
    pub created_at_ms: i64,
}

impl IncomingCallPushRequest {
    /// Validates identifiers and clamps display name metadata before dispatch.
    pub fn validate(&self) -> Result<(), AppError> {
        validate_call_id(&self.call_id)?;
        validate_non_nil_pair(self.conversation_id, "conversation_id")?;
        validate_non_nil_pair(self.caller_user_id, "caller_user_id")?;
        validate_non_nil_pair(self.recipient_user_id, "recipient_user_id")?;
        if self.created_at_ms <= 0 {
            return Err(AppError::InvalidInput {
                message: "created_at_ms must be positive".to_owned(),
            });
        }
        Ok(())
    }

    /// Returns a trimmed, length-bounded caller display name safe for push metadata.
    #[must_use]
    pub fn sanitized_caller_display_name(&self) -> String {
        sanitize_display_name(&self.caller_display_name)
    }
}

impl fmt::Debug for IncomingCallPushRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IncomingCallPushRequest")
            .field("call_id", &self.call_id)
            .field("conversation_id", &self.conversation_id)
            .field("caller_user_id", &self.caller_user_id)
            .field("caller_display_name", &"[REDACTED]")
            .field("recipient_user_id", &self.recipient_user_id)
            .field("media_kind", &self.media_kind)
            .field("created_at_ms", &self.created_at_ms)
            .finish()
    }
}

/// Reason why a ringing call push should be dismissed on background devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallCancelPushReason {
    Canceled,
    AnsweredElsewhere { winning_device_id: Uuid },
    Timeout,
    Rejected,
    Hangup,
}

impl CallCancelPushReason {
    /// Canonical lowercase reason string for PushKit/FCM payloads.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Canceled => "canceled",
            Self::AnsweredElsewhere { .. } => "answered_elsewhere",
            Self::Timeout => "timeout",
            Self::Rejected => "rejected",
            Self::Hangup => "hangup",
        }
    }

    /// Returns the winning device identifier when dismissed by `CallAnsweredElsewhere`.
    #[must_use]
    pub const fn winning_device_id(self) -> Option<Uuid> {
        match self {
            Self::AnsweredElsewhere { winning_device_id } => Some(winning_device_id),
            Self::Canceled | Self::Timeout | Self::Rejected | Self::Hangup => None,
        }
    }
}

/// Request to cancel or suppress ringing on offline/background callee devices (`US-017`, `US-021`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallCancelPushRequest {
    pub call_id: String,
    pub conversation_id: Uuid,
    pub caller_user_id: Uuid,
    pub recipient_user_id: Uuid,
    pub reason: CallCancelPushReason,
    /// Optional device to exclude (for example, the winning callee device on `CallAnswer`).
    pub exclude_device_id: Option<Uuid>,
    pub created_at_ms: i64,
}

impl CallCancelPushRequest {
    /// Validates identifiers before dispatch.
    pub fn validate(&self) -> Result<(), AppError> {
        validate_call_id(&self.call_id)?;
        validate_non_nil_pair(self.conversation_id, "conversation_id")?;
        validate_non_nil_pair(self.caller_user_id, "caller_user_id")?;
        validate_non_nil_pair(self.recipient_user_id, "recipient_user_id")?;
        if self.created_at_ms <= 0 {
            return Err(AppError::InvalidInput {
                message: "created_at_ms must be positive".to_owned(),
            });
        }
        Ok(())
    }
}

/// Zero-PII alert push request for offline chat messages (never embeds message body text).
#[derive(Clone, PartialEq, Eq)]
pub struct MessageAlertPushRequest {
    pub conversation_id: Uuid,
    pub sender_user_id: Uuid,
    pub sender_display_name: String,
    pub recipient_user_id: Uuid,
    pub created_at_ms: i64,
}

impl MessageAlertPushRequest {
    /// Validates identifiers before dispatch.
    pub fn validate(&self) -> Result<(), AppError> {
        validate_non_nil_pair(self.conversation_id, "conversation_id")?;
        validate_non_nil_pair(self.sender_user_id, "sender_user_id")?;
        validate_non_nil_pair(self.recipient_user_id, "recipient_user_id")?;
        if self.created_at_ms <= 0 {
            return Err(AppError::InvalidInput {
                message: "created_at_ms must be positive".to_owned(),
            });
        }
        Ok(())
    }

    /// Returns a trimmed, bounded sender display name safe for alert title metadata.
    #[must_use]
    pub fn sanitized_sender_display_name(&self) -> String {
        sanitize_display_name(&self.sender_display_name)
    }
}

impl fmt::Debug for MessageAlertPushRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageAlertPushRequest")
            .field("conversation_id", &self.conversation_id)
            .field("sender_user_id", &self.sender_user_id)
            .field("sender_display_name", &"[REDACTED]")
            .field("recipient_user_id", &self.recipient_user_id)
            .field("created_at_ms", &self.created_at_ms)
            .finish()
    }
}

/// Summary report returned by [`super::PushDispatcher`] without failing caller control flows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PushDispatchReport {
    pub blocked_by_user_block: bool,
    pub attempted: usize,
    pub delivered: usize,
    pub failed: usize,
    pub skipped_no_token: usize,
    pub skipped_circuit_open: usize,
    pub skipped_unconfigured: usize,
}

/// Outbound HTTP/2 push request prepared by the pure domain builder.
///
/// Custom [`fmt::Debug`] redacts URLs (which embed APNs device tokens), auth bearers, and bodies
/// (which embed FCM device tokens) to uphold Zero-PII across logs and panic traces.
#[derive(Clone)]
pub struct PushTransportRequest {
    pub provider: PushProvider,
    pub device_id: Uuid,
    pub url: Redacted<String>,
    pub headers: Vec<(String, String)>,
    pub auth_bearer: Option<Redacted<String>>,
    pub body_json: serde_json::Value,
}

impl fmt::Debug for PushTransportRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let header_names: Vec<&str> = self.headers.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("PushTransportRequest")
            .field("provider", &self.provider)
            .field("device_id", &self.device_id)
            .field("url", &"[REDACTED]")
            .field("header_names", &header_names)
            .field("has_auth_bearer", &self.auth_bearer.is_some())
            .field("body_json", &"[REDACTED]")
            .finish()
    }
}

fn validate_call_id(call_id: &str) -> Result<(), AppError> {
    let trimmed = call_id.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_PUSH_CALL_ID_CHARS {
        return Err(AppError::InvalidInput {
            message: format!("call_id must be 1..={MAX_PUSH_CALL_ID_CHARS} characters"),
        });
    }
    Ok(())
}

fn validate_non_nil_pair(id: Uuid, field: &str) -> Result<(), AppError> {
    if id.is_nil() {
        return Err(AppError::InvalidInput {
            message: format!("{field} must not be nil"),
        });
    }
    Ok(())
}

fn sanitize_display_name(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(MAX_CALLER_DISPLAY_NAME_CHARS)
        .collect()
}
