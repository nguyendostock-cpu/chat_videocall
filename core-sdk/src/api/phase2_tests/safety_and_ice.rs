//! ICE server caching, push token upload, abuse reporting, and account deletion tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tempfile::TempDir;
use tokio::net::TcpListener;

use crate::secrets::SecretString;

use super::super::auth::{delete_account, update_push_tokens};
use super::super::calls::get_ice_servers;
use super::super::contacts::report_abuse;
use super::super::dto::ClientPlatform;
use super::super::dto_auth::AbuseReportInput;
use super::super::error::CoreErrorCode;
use super::super::runtime::{CoreRuntime, META_CURRENT_USER_ID, META_DEVICE_ID, get_runtime};
use super::super::system::{init_core_sdk, set_mobile_secret_tokens, shutdown_core_sdk};
use super::super::tests::mock_wire::{make_live_cfg, read_http_req, write_http_json};
use super::super::tests::runtime_test_lock;

pub(super) async fn init_authed_runtime(
    dir: &TempDir,
    http_url: &str,
    ws_url: &str,
    user_id: &str,
    device_id: &str,
) -> Arc<CoreRuntime> {
    init_core_sdk(make_live_cfg(
        dir,
        ClientPlatform::Android,
        http_url,
        ws_url,
        "0.2.0",
        "wp19b-test",
    ))
    .await
    .expect("init");
    let rt = get_runtime().expect("rt");
    rt.persist_session_identity(user_id, device_id)
        .await
        .expect("persist");
    set_mobile_secret_tokens(Some("rt-safe-1".to_owned())).expect("hydrate");
    rt.http().set_session_credentials(
        Some(SecretString::new("jwt-safe-1")),
        Some(device_id.to_owned()),
    );
    rt
}

#[tokio::test]
async fn get_ice_servers_caches_and_refreshes_plus_store_safety_and_push_tokens_work() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let ice_hits = Arc::new(AtomicUsize::new(0));
    let srv = tokio::spawn(serve_phase2_http_requests(listener, Arc::clone(&ice_hits)));
    let dir = TempDir::new().expect("tempdir");
    let rt = init_authed_runtime(
        &dir,
        &format!("http://{addr}"),
        "ws://127.0.0.1:9/v1/ws",
        "u-safe-1",
        "dev-safe-1",
    )
    .await;

    // Act
    let ice1 = get_ice_servers().await.expect("ice 1");
    let ice2 = get_ice_servers().await.expect("ice 2 cached");
    update_push_tokens(Some("fcm-tok".to_owned()), Some("voip-tok".to_owned()))
        .await
        .expect("push tokens");
    let report_id = report_abuse(AbuseReportInput {
        target_user_id: Some("u-bad".to_owned()),
        conversation_id: Some("conv-1".to_owned()),
        message_id: None,
        reason_code: "SPAM".to_owned(),
        details: Some("spam links".to_owned()),
    })
    .await
    .expect("report abuse");
    let bad_del = delete_account("wrong-pw".to_owned())
        .await
        .expect_err("wrong pw must fail");
    assert_eq!(rt.current_user_id().as_deref(), Some("u-safe-1"));
    drop(rt);
    delete_account("right-pw".to_owned())
        .await
        .expect("right pw deletes account");
    srv.await.expect("http server");

    // Assert
    assert_eq!((ice1.ice_servers.len(), ice2.ice_servers.len()), (2, 2));
    assert_eq!(ice_hits.load(Ordering::SeqCst), 1);
    assert_eq!(report_id, "rep-001");
    assert_eq!(bad_del.code, CoreErrorCode::Forbidden);
    assert_deleted_account_clean().await;
    shutdown_core_sdk().await.expect("shutdown");
}

async fn assert_deleted_account_clean() {
    let rt_after = super::super::runtime::get_runtime().expect("reopened runtime");
    assert!(rt_after.current_user_id().is_none());
    assert!(!rt_after.has_refresh_token().expect("has rt"));
    let reader = rt_after.storage().reader();
    let uid = reader
        .get_local_meta(META_CURRENT_USER_ID)
        .await
        .expect("u");
    let did = reader.get_local_meta(META_DEVICE_ID).await.expect("d");
    assert!(uid.is_none() && did.is_none());
}

async fn serve_phase2_http_requests(listener: TcpListener, ice_hits: Arc<AtomicUsize>) {
    for _ in 0..5 {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let req = read_http_req(&mut sock).await;
        if req.starts_with("GET /api/v1/calls/ice-servers ") {
            ice_hits.fetch_add(1, Ordering::SeqCst);
            write_http_json(
                &mut sock,
                "200 OK",
                r#"{"ttl_secs":43200,"ice_servers":[{"urls":["stun:turn.example:3478"]},{"urls":["turns:turn.example:443?transport=tcp"],"username":"1700000:u1","credential":"hmac-cred"}]}"#,
            )
            .await;
        } else if req.starts_with("PUT /api/v1/devices/current/push-token ") {
            write_http_json(&mut sock, "204 No Content", "").await;
        } else if req.starts_with("POST /api/v1/reports ") {
            write_http_json(
                &mut sock,
                "201 Created",
                r#"{"report_id":"rep-001","status":"OPEN"}"#,
            )
            .await;
        } else if req.starts_with("DELETE /api/v1/users/me ") && req.contains("wrong-pw") {
            write_http_json(
                &mut sock,
                "403 Forbidden",
                r#"{"error_code":"FORBIDDEN","message":"wrong password"}"#,
            )
            .await;
        } else if req.starts_with("DELETE /api/v1/users/me ") && req.contains("right-pw") {
            write_http_json(&mut sock, "204 No Content", "").await;
        } else {
            write_http_json(&mut sock, "404 Not Found", "{}").await;
        }
    }
}
