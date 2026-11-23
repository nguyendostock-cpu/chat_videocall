//! Pure Functional Core for abuse report validation (`US-006`, `WP-14`).

use uuid::Uuid;

use chat_common::error::AppError;

use super::types::{
    CreateReportRequest, MAX_REPORT_DETAILS_CHARS, ReportReason, ValidatedReportInput,
};

/// Parses and normalizes a client `reason_code` into the canonical [`ReportReason`] set.
///
/// Maps store-safety sub-categories (`CSAM`, `VIOLENCE`) onto `ILLEGAL_CONTENT` so every
/// accepted code satisfies `PostgreSQL`'s `chk_abuse_reports_reason` constraint.
pub fn parse_reason_code(raw: &str) -> Result<ReportReason, AppError> {
    let normalized = raw.trim().to_ascii_uppercase();
    match normalized.as_str() {
        "SPAM" => Ok(ReportReason::Spam),
        "HARASSMENT" => Ok(ReportReason::Harassment),
        "ILLEGAL_CONTENT" | "CSAM" | "VIOLENCE" => Ok(ReportReason::IllegalContent),
        "IMPERSONATION" => Ok(ReportReason::Impersonation),
        "OTHER" => Ok(ReportReason::Other),
        _ => Err(AppError::InvalidInput {
            message:
                "reason_code must be SPAM, HARASSMENT, ILLEGAL_CONTENT, IMPERSONATION, or OTHER"
                    .to_owned(),
        }),
    }
}

/// Validates report targets, self-report prohibition, reason code, and optional details.
pub fn validate_report_input(
    reporter_id: Uuid,
    req: CreateReportRequest,
) -> Result<ValidatedReportInput, AppError> {
    validate_targets(
        reporter_id,
        req.target_user_id,
        req.conversation_id,
        req.message_id,
    )?;
    let reason_code = parse_reason_code(&req.reason_code)?;
    let details = normalize_details(req.details)?;

    Ok(ValidatedReportInput {
        target_user_id: req.target_user_id,
        conversation_id: req.conversation_id,
        message_id: req.message_id,
        reason_code,
        details,
    })
}

fn validate_targets(
    reporter_id: Uuid,
    target_user_id: Option<Uuid>,
    conversation_id: Option<Uuid>,
    message_id: Option<Uuid>,
) -> Result<(), AppError> {
    if target_user_id.is_none() && conversation_id.is_none() && message_id.is_none() {
        return Err(AppError::InvalidInput {
            message: "at least one of target_user_id, conversation_id, or message_id is required"
                .to_owned(),
        });
    }
    if target_user_id == Some(reporter_id) {
        return Err(AppError::InvalidInput {
            message: "cannot report yourself".to_owned(),
        });
    }
    Ok(())
}

fn normalize_details(raw: Option<String>) -> Result<Option<String>, AppError> {
    let Some(text) = raw else {
        return Ok(None);
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > MAX_REPORT_DETAILS_CHARS {
        return Err(AppError::InvalidInput {
            message: format!("details must be at most {MAX_REPORT_DETAILS_CHARS} characters"),
        });
    }
    Ok(Some(trimmed.to_owned()))
}
