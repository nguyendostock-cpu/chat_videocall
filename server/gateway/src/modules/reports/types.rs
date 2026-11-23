//! DTOs and validated domain types for `/api/v1/reports` (`US-006`, `WP-14`).

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Maximum optional details length matching `abuse_reports.details VARCHAR(1000)`.
pub const MAX_REPORT_DETAILS_CHARS: usize = 1_000;

/// Canonical `abuse_reports.reason_code` values enforced by `chk_abuse_reports_reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReportReason {
    Spam,
    Harassment,
    IllegalContent,
    Impersonation,
    Other,
}

impl ReportReason {
    /// Canonical uppercase database representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Spam => "SPAM",
            Self::Harassment => "HARASSMENT",
            Self::IllegalContent => "ILLEGAL_CONTENT",
            Self::Impersonation => "IMPERSONATION",
            Self::Other => "OTHER",
        }
    }
}

/// Request payload for `POST /api/v1/reports` (`api-design.md` §3.2 C).
#[derive(Clone, Deserialize)]
pub struct CreateReportRequest {
    #[serde(alias = "reported_user_id")]
    pub target_user_id: Option<Uuid>,
    pub conversation_id: Option<Uuid>,
    pub message_id: Option<Uuid>,
    pub reason_code: String,
    pub details: Option<String>,
}

impl fmt::Debug for CreateReportRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateReportRequest")
            .field("target_user_id", &self.target_user_id)
            .field("conversation_id", &self.conversation_id)
            .field("message_id", &self.message_id)
            .field("reason_code", &self.reason_code)
            .field("has_details", &self.details.is_some())
            .finish()
    }
}

/// Response payload for `POST /api/v1/reports` (`201 Created`).
#[derive(Debug, Clone, Serialize)]
pub struct CreateReportResponse {
    pub report_id: Uuid,
    pub status: &'static str,
}

/// Validated abuse report input parsed at the HTTP boundary (`Parse, Don't Validate`).
#[derive(Clone, PartialEq, Eq)]
pub struct ValidatedReportInput {
    pub target_user_id: Option<Uuid>,
    pub conversation_id: Option<Uuid>,
    pub message_id: Option<Uuid>,
    pub reason_code: ReportReason,
    pub details: Option<String>,
}

impl fmt::Debug for ValidatedReportInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValidatedReportInput")
            .field("target_user_id", &self.target_user_id)
            .field("conversation_id", &self.conversation_id)
            .field("message_id", &self.message_id)
            .field("reason_code", &self.reason_code)
            .field("has_details", &self.details.is_some())
            .finish()
    }
}

/// Persistence parameters for inserting an `abuse_reports` row.
#[derive(Clone)]
pub struct CreateReportParams {
    pub report_id: Uuid,
    pub reporter_id: Uuid,
    pub target_user_id: Option<Uuid>,
    pub conversation_id: Option<Uuid>,
    pub message_id: Option<Uuid>,
    pub reason_code: ReportReason,
    pub details: Option<String>,
    pub created_at: DateTime<Utc>,
}

impl fmt::Debug for CreateReportParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateReportParams")
            .field("report_id", &self.report_id)
            .field("reporter_id", &self.reporter_id)
            .field("target_user_id", &self.target_user_id)
            .field("conversation_id", &self.conversation_id)
            .field("message_id", &self.message_id)
            .field("reason_code", &self.reason_code)
            .field("has_details", &self.details.is_some())
            .field("created_at", &self.created_at)
            .finish()
    }
}
