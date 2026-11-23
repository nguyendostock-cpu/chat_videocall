use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Request, StatusCode, header};
use chrono::{TimeZone, Utc};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::error::ErrorCode;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};

use super::{
    CreateReportRequest, InMemoryReportsRepository, MAX_REPORT_DETAILS_CHARS, ReportReason,
    ReportsState, parse_reason_code, router, validate_report_input,
};
use crate::audit::{AuditAction, AuditLogger, InMemoryAuditSink};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::middleware::real_ip::TrustedProxies;
use crate::ws::session::MokaSessionRevocationCache;

#[derive(Clone)]
struct TestState {
    reports: ReportsState,
    jwt: AuthJwtState,
    proxies: TrustedProxies,
}

impl FromRef<TestState> for ReportsState {
    fn from_ref(input: &TestState) -> Self {
        input.reports.clone()
    }
}

impl FromRef<TestState> for AuthJwtState {
    fn from_ref(input: &TestState) -> Self {
        input.jwt.clone()
    }
}

impl FromRef<TestState> for TrustedProxies {
    fn from_ref(input: &TestState) -> Self {
        input.proxies.clone()
    }
}

struct ReportHarness {
    app: Router,
    token: String,
    reporter_id: Uuid,
    repo: Arc<InMemoryReportsRepository>,
    audit_sink: Arc<InMemoryAuditSink>,
}

fn build_harness() -> ReportHarness {
    let now = Utc.with_ymd_and_hms(2026, 11, 23, 10, 0, 0).unwrap();
    let clock: Arc<dyn chat_common::clock::Clock> = Arc::new(FixedClock::new(now));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [33_u8; 32],
        "chat-gateway",
        "chat-client",
    ));
    let jwt = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock),
    );
    let reporter_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let token = jwt
        .jwt_codec
        .issue_access_token(
            reporter_id,
            device_id,
            1,
            clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap()
        .expose()
        .clone();

    let repo = Arc::new(InMemoryReportsRepository::new());
    let audit_sink = Arc::new(InMemoryAuditSink::new(64));
    let audit = Arc::new(AuditLogger::new(
        Arc::clone(&audit_sink) as Arc<dyn crate::audit::AuditSink>,
        Arc::clone(&clock),
        [9_u8; 32],
    ));
    let reports = ReportsState::new(
        Arc::clone(&repo) as Arc<dyn super::ReportsRepository>,
        Arc::new(RateLimitState::new()),
        audit,
        clock,
    );

    let app = router().with_state(TestState {
        reports,
        jwt,
        proxies: TrustedProxies::loopback_only(),
    });
    ReportHarness {
        app,
        token,
        reporter_id,
        repo,
        audit_sink,
    }
}

fn post_report_req(token: &str, body: &Value) -> Request<Body> {
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/v1/reports")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    req.extensions_mut()
        .insert(axum::extract::ConnectInfo(std::net::SocketAddr::new(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            40000,
        )));
    req
}

#[test]
fn domain_validates_reason_codes_and_rejects_self_or_empty_target() {
    // Arrange
    let reporter = Uuid::now_v7();

    // Act & Assert: canonical & mapped reason codes
    assert_eq!(parse_reason_code("spam").unwrap(), ReportReason::Spam);
    assert_eq!(
        parse_reason_code("HARASSMENT").unwrap(),
        ReportReason::Harassment
    );
    assert_eq!(
        parse_reason_code("CSAM").unwrap(),
        ReportReason::IllegalContent
    );
    assert_eq!(
        parse_reason_code("violence").unwrap(),
        ReportReason::IllegalContent
    );
    assert_eq!(
        parse_reason_code("IMPERSONATION").unwrap(),
        ReportReason::Impersonation
    );
    assert_eq!(parse_reason_code("other").unwrap(), ReportReason::Other);
    assert!(parse_reason_code("BOGUS").is_err());

    let missing_target = validate_report_input(
        reporter,
        CreateReportRequest {
            target_user_id: None,
            conversation_id: None,
            message_id: None,
            reason_code: "SPAM".to_owned(),
            details: None,
        },
    );
    assert_eq!(
        missing_target.unwrap_err().error_code(),
        ErrorCode::InvalidInput
    );

    let self_report = validate_report_input(
        reporter,
        CreateReportRequest {
            target_user_id: Some(reporter),
            conversation_id: None,
            message_id: None,
            reason_code: "SPAM".to_owned(),
            details: None,
        },
    );
    assert_eq!(
        self_report.unwrap_err().error_code(),
        ErrorCode::InvalidInput
    );

    let oversized = validate_report_input(
        reporter,
        CreateReportRequest {
            target_user_id: Some(Uuid::now_v7()),
            conversation_id: None,
            message_id: None,
            reason_code: "OTHER".to_owned(),
            details: Some("x".repeat(MAX_REPORT_DETAILS_CHARS + 1)),
        },
    );
    assert_eq!(oversized.unwrap_err().error_code(), ErrorCode::InvalidInput);
}

#[tokio::test]
async fn create_report_persists_open_status_and_zero_pii_audit() {
    // Arrange
    let h = build_harness();
    let target = Uuid::now_v7();
    let body = json!({
        "reported_user_id": target,
        "reason_code": "HARASSMENT",
        "details": "Repeated unsolicited messages from user@secret.example"
    });

    // Act
    let res = h
        .app
        .oneshot(post_report_req(&h.token, &body))
        .await
        .unwrap();

    // Assert
    assert_eq!(res.status(), StatusCode::CREATED);
    let bytes = axum::body::to_bytes(res.into_body(), 8 * 1024)
        .await
        .unwrap();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed["status"], "OPEN");
    assert!(parsed["report_id"].as_str().is_some());

    let records = h.repo.records().await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].reporter_id, h.reporter_id);
    assert_eq!(records[0].target_user_id, Some(target));
    assert_eq!(records[0].reason_code, ReportReason::Harassment);

    let audits = h.audit_sink.snapshot();
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].action, AuditAction::AbuseReported);
    let meta_str = audits[0].metadata.to_string();
    assert!(!meta_str.contains("secret.example"));
    assert!(!meta_str.contains("Repeated unsolicited"));
}

#[tokio::test]
async fn create_report_enforces_10_per_hour_gcra_and_rejects_self_report() {
    // Arrange
    let h = build_harness();
    let conv_id = Uuid::now_v7();
    h.repo.add_member(conv_id, h.reporter_id).await;
    let valid_body = json!({
        "conversation_id": conv_id,
        "reason_code": "SPAM"
    });

    // Act: 10 valid reports succeed, 11th hits 429 RATE_LIMITED
    for _ in 0..10 {
        let ok_res = h
            .app
            .clone()
            .oneshot(post_report_req(&h.token, &valid_body))
            .await
            .unwrap();
        assert_eq!(ok_res.status(), StatusCode::CREATED);
    }
    let throttled = h
        .app
        .oneshot(post_report_req(&h.token, &valid_body))
        .await
        .unwrap();
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);

    // Arrange & Act: fresh harness tests self-report rejection (400)
    let h2 = build_harness();
    let self_body = json!({
        "target_user_id": h2.reporter_id,
        "reason_code": "SPAM"
    });
    let self_res = h2
        .app
        .oneshot(post_report_req(&h2.token, &self_body))
        .await
        .unwrap();

    // Assert
    assert_eq!(self_res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn sec_g2_m02_rejects_non_member_conversation_and_message_reports_with_403() {
    // Arrange
    let h = build_harness();
    let member_conv = Uuid::now_v7();
    let foreign_conv = Uuid::now_v7();
    let msg_in_foreign_conv = Uuid::now_v7();
    let unknown_msg_id = Uuid::now_v7();
    h.repo.add_member(member_conv, h.reporter_id).await;
    h.repo.add_message(msg_in_foreign_conv, foreign_conv).await;

    // Act & Assert: non-member conv, mismatched message, and foreign/unknown msg-only -> 403
    let forbidden_cases = [
        json!({ "conversation_id": foreign_conv, "reason_code": "SPAM" }),
        json!({
            "conversation_id": member_conv,
            "message_id": msg_in_foreign_conv,
            "reason_code": "HARASSMENT"
        }),
        json!({ "message_id": msg_in_foreign_conv, "reason_code": "SPAM" }),
        json!({ "message_id": unknown_msg_id, "reason_code": "SPAM" }),
    ];
    for payload in forbidden_cases {
        let res = h
            .app
            .clone()
            .oneshot(post_report_req(&h.token, &payload))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }
    assert!(h.repo.records().await.is_empty());
    assert!(h.audit_sink.snapshot().is_empty());
}

#[tokio::test]
async fn sec_g2_m02_allows_member_reports_for_active_and_expired_messages() {
    // Arrange
    let h = build_harness();
    let member_conv = Uuid::now_v7();
    let msg_in_member_conv = Uuid::now_v7();
    let expired_msg_id = Uuid::now_v7();
    h.repo.add_member(member_conv, h.reporter_id).await;
    h.repo.add_message(msg_in_member_conv, member_conv).await;

    // Act & Assert: member conv + matching msg, expired msg, and msg-only -> 201 CREATED
    let allowed_cases = [
        json!({
            "conversation_id": member_conv,
            "message_id": msg_in_member_conv,
            "reason_code": "SPAM"
        }),
        json!({
            "conversation_id": member_conv,
            "message_id": expired_msg_id,
            "reason_code": "OTHER"
        }),
        json!({ "message_id": msg_in_member_conv, "reason_code": "HARASSMENT" }),
    ];
    for payload in allowed_cases {
        let res = h
            .app
            .clone()
            .oneshot(post_report_req(&h.token, &payload))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
    }
    assert_eq!(h.repo.records().await.len(), 3);
}
