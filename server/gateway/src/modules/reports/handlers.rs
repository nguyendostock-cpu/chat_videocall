//! HTTP handlers and router for `/api/v1/reports` (`US-006`, `WP-14`).

use std::sync::Arc;

use axum::extract::{FromRef, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::json;
use sqlx::PgPool;
use tracing::info;
use uuid::Uuid;

use chat_common::clock::Clock;

use crate::audit::{AuditAction, AuditEventInput, AuditLogger};
use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};
use crate::middleware::real_ip::{ClientIp, TrustedProxies};

use super::domain::validate_report_input;
use super::repo::{PgReportsRepository, ReportsRepository};
use super::types::{CreateReportParams, CreateReportRequest, CreateReportResponse};

/// Shared state for `/api/v1/reports` routes.
#[derive(Debug, Clone)]
pub struct ReportsState {
    pub repo: Arc<dyn ReportsRepository>,
    pub rate_limiter: Arc<RateLimitState>,
    pub audit: Arc<AuditLogger>,
    pub clock: Arc<dyn Clock>,
}

impl ReportsState {
    /// Creates [`ReportsState`] from an explicit [`ReportsRepository`].
    #[must_use]
    pub fn new(
        repo: Arc<dyn ReportsRepository>,
        rate_limiter: Arc<RateLimitState>,
        audit: Arc<AuditLogger>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            repo,
            rate_limiter,
            audit,
            clock,
        }
    }

    /// Creates production [`ReportsState`] backed by `PostgreSQL`.
    #[must_use]
    pub fn from_pg(
        pool: PgPool,
        rate_limiter: Arc<RateLimitState>,
        audit: Arc<AuditLogger>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self::new(
            Arc::new(PgReportsRepository::new(pool)),
            rate_limiter,
            audit,
            clock,
        )
    }
}

/// `POST /api/v1/reports` (`<= 10/hour/user` GCRA, Store Safety `US-006`).
pub async fn create_report(
    State(state): State<ReportsState>,
    principal: AuthPrincipal,
    ClientIp(client_ip): ClientIp,
    req_id: RequestId,
    Json(body): Json<CreateReportRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::AbuseReportUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let validated = validate_report_input(principal.user_id, body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let report_id = Uuid::now_v7();
    let reason_str = validated.reason_code.as_str();
    let has_target_user = validated.target_user_id.is_some();
    let has_conversation = validated.conversation_id.is_some();
    let has_message = validated.message_id.is_some();

    let created_id = state
        .repo
        .create_report(CreateReportParams {
            report_id,
            reporter_id: principal.user_id,
            target_user_id: validated.target_user_id,
            conversation_id: validated.conversation_id,
            message_id: validated.message_id,
            reason_code: validated.reason_code,
            details: validated.details,
            created_at: state.clock.now_utc(),
        })
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    record_report_audit(
        &state,
        &principal,
        client_ip,
        created_id,
        reason_str,
        has_target_user,
        has_conversation,
        has_message,
    )
    .await;

    info!(
        service = "gateway",
        request_id = %req_id.0,
        user_id_hash = %state.audit.user_id_hash(principal.user_id),
        reason_code = reason_str,
        "abuse report created"
    );

    Ok((
        StatusCode::CREATED,
        Json(CreateReportResponse {
            report_id: created_id,
            status: "OPEN",
        }),
    ))
}

/// Mounts `POST /api/v1/reports`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    ReportsState: FromRef<S>,
    AuthJwtState: FromRef<S>,
    TrustedProxies: FromRef<S>,
{
    Router::new().route("/api/v1/reports", post(create_report))
}

#[allow(clippy::too_many_arguments)]
async fn record_report_audit(
    state: &ReportsState,
    principal: &AuthPrincipal,
    client_ip: std::net::IpAddr,
    report_id: Uuid,
    reason_code: &str,
    has_target_user: bool,
    has_conversation: bool,
    has_message: bool,
) {
    state
        .audit
        .log_event(AuditEventInput {
            actor_user_id: Some(principal.user_id),
            actor_device_id: Some(principal.device_id),
            actor_ip: Some(client_ip),
            action: AuditAction::AbuseReported,
            target_type: Some("abuse_reports"),
            target_id: Some(report_id),
            metadata: json!({
                "reason_code": reason_code,
                "has_target_user": has_target_user,
                "has_conversation": has_conversation,
                "has_message": has_message,
            }),
        })
        .await;
}
