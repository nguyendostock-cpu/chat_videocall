//! Abuse Reports REST VSA slice (`POST /api/v1/reports`, Store Safety `US-006`, `WP-14`).

mod domain;
mod handlers;
mod repo;
mod types;

pub use domain::{parse_reason_code, validate_report_input};
pub use handlers::{ReportsState, create_report, router};
pub use repo::{InMemoryReportsRepository, PgReportsRepository, ReportsRepository};
pub use types::{
    CreateReportParams, CreateReportRequest, CreateReportResponse, MAX_REPORT_DETAILS_CHARS,
    ReportReason, ValidatedReportInput,
};

#[cfg(test)]
mod tests;
