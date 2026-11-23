//! Live PG18 integration tests for Store Safety (`US-006`, `WP-19a`):
//! - `POST /api/v1/reports` (`201`, `abuse_reports` `'OPEN'`, `audit_logs`, self-report `400`, `10/h` -> `429`)
//! - `DELETE /api/v1/users/me` (wrong password rejected, owner transfer to `ADMIN`/`MEMBER`,
//!   `revoked_device_events` `ACCOUNT_DELETED`, `401 SESSION_REVOKED`, WS `ForceLogout`,
//!   PII anonymization freeing username & email for new registration).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use uuid::Uuid;

use chat_gateway::audit::AuditAction;
use chat_gateway::ws::{
    CURRENT_PROTOCOL_VERSION, DecodedEnvelope, WsFrameTransport, WsStreamFrame, codec,
    serve_websocket_session,
};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use common::{TestGateway, TestUser, spawn_test_gateway};

struct TestWsTransport {
    rx: mpsc::Receiver<WsStreamFrame>,
    tx: mpsc::Sender<WsStreamFrame>,
}

#[async_trait]
impl WsFrameTransport for TestWsTransport {
    async fn recv_frame(&mut self) -> Option<Result<WsStreamFrame, String>> {
        self.rx.recv().await.map(Ok)
    }

    async fn send_frame(&mut self, frame: WsStreamFrame) -> Result<(), String> {
        self.tx.send(frame).await.map_err(|err| err.to_string())
    }
}

struct WsHandle {
    tx: mpsc::Sender<WsStreamFrame>,
    rx: mpsc::Receiver<WsStreamFrame>,
    task: tokio::task::JoinHandle<()>,
}

impl WsHandle {
    async fn connect(gw: &TestGateway, user: &TestUser) -> Self {
        let (c2s_tx, c2s_rx) = mpsc::channel(32);
        let (s2c_tx, mut s2c_rx) = mpsc::channel(32);
        let mut transport = TestWsTransport {
            rx: c2s_rx,
            tx: s2c_tx,
        };
        let deps = Arc::clone(&gw.running.state.ws_deps);
        let task = tokio::spawn(async move {
            serve_websocket_session(&mut transport, deps).await;
        });

        let hello = proto::WirePayload {
            body: Some(wire_payload::Body::ClientHello(proto::ClientHello {
                protocol_version: CURRENT_PROTOCOL_VERSION,
                access_token: user.access_token.clone(),
                device_id: user.device_id.to_string(),
                platform: proto::Platform::Linux as i32,
                app_version: "0.2.0-test".to_owned(),
                supports_zstd: false,
                capabilities: Vec::new(),
            })),
        };
        let wire = codec::encode_envelope(1, 0, hello, false).unwrap();
        c2s_tx.send(WsStreamFrame::Binary(wire)).await.unwrap();
        let reply = recv_env(&mut s2c_rx).await;
        assert!(matches!(
            reply.payload.body,
            Some(wire_payload::Body::ServerHello(_))
        ));
        Self {
            tx: c2s_tx,
            rx: s2c_rx,
            task,
        }
    }

    async fn expect_force_logout(&mut self, expected_reason: &str) {
        let env = recv_env(&mut self.rx).await;
        match env.payload.body {
            Some(wire_payload::Body::ForceLogout(fl)) => {
                assert_eq!(fl.reason, expected_reason);
            }
            other => panic!("expected ForceLogout({expected_reason}), got {other:?}"),
        }
    }

    async fn close(self) {
        drop(self.tx);
        let _ = self.task.await;
    }
}

async fn recv_env(rx: &mut mpsc::Receiver<WsStreamFrame>) -> DecodedEnvelope {
    let frame = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("ws frame timeout")
        .expect("ws channel open");
    match frame {
        WsStreamFrame::Binary(bytes) => codec::decode_envelope(&bytes).expect("decode envelope"),
        other => panic!("expected Binary frame, got {other:?}"),
    }
}

async fn post_report(gw: &TestGateway, token: &str, body: Value) -> (u16, Value) {
    let resp = gw
        .http
        .post(format!("{}/api/v1/reports", gw.base_url))
        .header("authorization", TestGateway::bearer(token))
        .json(&body)
        .send()
        .await
        .expect("POST /api/v1/reports");
    let status = resp.status().as_u16();
    let parsed: Value = resp.json().await.expect("parse report JSON");
    (status, parsed)
}

async fn assert_report_and_audit_rows(gw: &TestGateway, report_id: Uuid, reporter_id: Uuid) {
    let (db_status, db_reason): (String, String) =
        sqlx::query_as("SELECT status, reason_code FROM abuse_reports WHERE id = $1")
            .bind(report_id)
            .fetch_one(&gw.running.state.pool)
            .await
            .expect("query abuse_reports");
    assert_eq!(db_status, "OPEN");
    assert_eq!(db_reason, "HARASSMENT");

    let (audit_action, audit_meta): (String, Value) = sqlx::query_as(
        "SELECT action, metadata FROM audit_logs WHERE target_id = $1 AND actor_user_id = $2",
    )
    .bind(report_id)
    .bind(reporter_id)
    .fetch_one(&gw.running.state.pool)
    .await
    .expect("query audit_logs");
    assert_eq!(audit_action, AuditAction::AbuseReported.as_str());
    assert!(!audit_meta.to_string().contains("Private complaint details"));
}

#[tokio::test]
async fn abuse_reports_persistence_audit_self_guard_and_gcra_10_per_hour_live_pg() {
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let reporter = gw.register_user("rep_a").await;
    let offender = gw.register_user("rep_b").await;

    let (self_st, self_body) = post_report(
        &gw,
        &offender.access_token,
        json!({ "target_user_id": offender.user_id, "reason_code": "SPAM" }),
    )
    .await;
    assert_eq!(self_st, 400);
    assert_eq!(self_body["error_code"], json!("INVALID_INPUT"));

    let (st1, body1) = post_report(
        &gw,
        &reporter.access_token,
        json!({
            "target_user_id": offender.user_id,
            "reason_code": "HARASSMENT",
            "details": "Private complaint details should stay out of audit_logs"
        }),
    )
    .await;
    assert_eq!(st1, 201);
    assert_eq!(body1["status"], json!("OPEN"));
    let report_id = Uuid::parse_str(body1["report_id"].as_str().unwrap()).unwrap();
    assert_report_and_audit_rows(&gw, report_id, reporter.user_id).await;

    for _ in 1..10 {
        let (st, _) = post_report(
            &gw,
            &reporter.access_token,
            json!({ "target_user_id": offender.user_id, "reason_code": "SPAM" }),
        )
        .await;
        assert_eq!(st, 201);
    }
    let (st_11, body_11) = post_report(
        &gw,
        &reporter.access_token,
        json!({ "target_user_id": offender.user_id, "reason_code": "SPAM" }),
    )
    .await;
    assert_eq!(st_11, 429);
    assert_eq!(body_11["error_code"], json!("RATE_LIMITED"));

    gw.shutdown().await;
}

async fn setup_owned_group(
    gw: &TestGateway,
    owner: &TestUser,
    admin_member: &TestUser,
    regular_member: &TestUser,
) -> Uuid {
    let created: Value = gw
        .http
        .post(format!("{}/api/v1/conversations", gw.base_url))
        .header("authorization", TestGateway::bearer(&owner.access_token))
        .json(&json!({
            "conv_type": "GROUP",
            "title": "Transfer On Delete Group",
            "member_user_ids": [admin_member.user_id, regular_member.user_id]
        }))
        .send()
        .await
        .expect("POST /conversations")
        .json()
        .await
        .unwrap();
    let group_id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();

    let promote = gw
        .http
        .patch(format!(
            "{}/api/v1/conversations/{group_id}/members/{}",
            gw.base_url, admin_member.user_id
        ))
        .header("authorization", TestGateway::bearer(&owner.access_token))
        .json(&json!({ "role": "ADMIN" }))
        .send()
        .await
        .expect("PATCH promote ADMIN");
    assert_eq!(promote.status(), 200);
    group_id
}

async fn assert_deleted_user_db_state(
    gw: &TestGateway,
    victim: &TestUser,
    group_id: Uuid,
    expected_new_owner_id: Uuid,
) {
    let (new_owner_role,): (String,) = sqlx::query_as(
        "SELECT role FROM conversation_members WHERE conversation_id = $1 AND user_id = $2",
    )
    .bind(group_id)
    .bind(expected_new_owner_id)
    .fetch_one(&gw.running.state.pool)
    .await
    .expect("query successor role");
    assert_eq!(new_owner_role, "OWNER");

    let (victim_memberships,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM conversation_members WHERE user_id = $1")
            .bind(victim.user_id)
            .fetch_one(&gw.running.state.pool)
            .await
            .unwrap();
    assert_eq!(victim_memberships, 0);

    let (revoke_reason,): (String,) = sqlx::query_as(
        "SELECT reason FROM revoked_device_events WHERE device_id = $1 AND user_id = $2",
    )
    .bind(victim.device_id)
    .bind(victim.user_id)
    .fetch_one(&gw.running.state.pool)
    .await
    .expect("query revoked_device_events");
    assert_eq!(revoke_reason, "ACCOUNT_DELETED");

    let (status, username, email, display_name): (String, String, String, String) =
        sqlx::query_as("SELECT status, username, email, display_name FROM users WHERE id = $1")
            .bind(victim.user_id)
            .fetch_one(&gw.running.state.pool)
            .await
            .expect("query anonymized user");
    assert_eq!(status, "DELETED");
    assert_eq!(display_name, "Deleted User");
    assert_ne!(username, victim.username);
    assert_ne!(email, victim.email);
}

async fn assert_old_jwt_revoked_and_reregister_succeeds(gw: &TestGateway, victim: &TestUser) {
    let old_jwt_resp = gw
        .http
        .get(format!("{}/api/v1/users/me", gw.base_url))
        .header("authorization", TestGateway::bearer(&victim.access_token))
        .send()
        .await
        .unwrap();
    assert_eq!(old_jwt_resp.status(), 401);
    let err_json: Value = old_jwt_resp.json().await.unwrap();
    assert_eq!(err_json["error_code"], json!("SESSION_REVOKED"));

    let rereg = gw
        .http
        .post(format!("{}/api/v1/auth/register", gw.base_url))
        .json(&json!({
            "username": victim.username,
            "email": victim.email,
            "password": "Fresh!Password_2026",
            "display_name": "Reborn User",
            "device_name": "Fresh Device",
            "platform": "LINUX",
            "app_version": "0.2.0-test",
            "invite_code": null
        }))
        .send()
        .await
        .expect("re-register freed username/email");
    assert_eq!(rereg.status(), 201);
}

#[tokio::test]
async fn delete_account_verifies_password_transfers_owner_revokes_and_frees_pii_live_pg() {
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let victim = gw.register_user("del_v").await;
    let admin_member = gw.register_user("del_adm").await;
    let regular_member = gw.register_user("del_mem").await;
    let group_id = setup_owned_group(&gw, &victim, &admin_member, &regular_member).await;
    let mut victim_ws = WsHandle::connect(&gw, &victim).await;

    let bad_pw = gw
        .http
        .delete(format!("{}/api/v1/users/me", gw.base_url))
        .header("authorization", TestGateway::bearer(&victim.access_token))
        .json(&json!({ "current_password": "WrongPassword!123" }))
        .send()
        .await
        .expect("DELETE /users/me wrong pw");
    assert_eq!(bad_pw.status(), 401);
    let still_active = gw
        .http
        .get(format!("{}/api/v1/users/me", gw.base_url))
        .header("authorization", TestGateway::bearer(&victim.access_token))
        .send()
        .await
        .unwrap();
    assert_eq!(still_active.status(), 200);

    let deleted = gw
        .http
        .delete(format!("{}/api/v1/users/me", gw.base_url))
        .header("authorization", TestGateway::bearer(&victim.access_token))
        .json(&json!({ "current_password": victim.password }))
        .send()
        .await
        .expect("DELETE /users/me valid pw");
    assert_eq!(deleted.status(), 204);
    victim_ws.expect_force_logout("ACCOUNT_DELETED").await;
    victim_ws.close().await;

    assert_deleted_user_db_state(&gw, &victim, group_id, admin_member.user_id).await;
    assert_old_jwt_revoked_and_reregister_succeeds(&gw, &victim).await;
    gw.shutdown().await;
}
