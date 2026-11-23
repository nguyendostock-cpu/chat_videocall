//! Single-flight token refresh, rotation, and terminal `SESSION_REVOKED` handling tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::net::TcpListener;

use crate::secrets::{KEY_REFRESH_TOKEN, KeyringSecretStore, SecretStore as _, SecretString};
use crate::transport::CoreErrorCode;

use super::super::{HttpClient, HttpClientConfig};
use super::fixtures::{read_http_request, write_json_response};

async fn serve_refresh_sequence(listener: TcpListener, refresh_calls: Arc<AtomicUsize>) {
    for step in 0..3_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let req = read_http_request(&mut sock).await;
        match step {
            0 => {
                assert!(req.starts_with("GET /api/v1/users/me "));
                assert!(req.contains("authorization: Bearer expired-jwt"));
                write_json_response(
                    &mut sock,
                    "401 Unauthorized",
                    r#"{"error_code":"UNAUTHENTICATED","message":"expired","request_id":"r1","retry_after_secs":null}"#,
                )
                .await;
            }
            1 => {
                assert!(req.starts_with("POST /api/v1/auth/refresh "));
                assert!(req.contains("rt-old-1"));
                refresh_calls.fetch_add(1, Ordering::Relaxed);
                write_json_response(
                    &mut sock,
                    "200 OK",
                    r#"{"access_token":"fresh-jwt-2","access_expires_in_secs":900,"refresh_token":"rt-rotated-2"}"#,
                )
                .await;
            }
            2 => {
                assert!(req.starts_with("GET /api/v1/users/me "));
                assert!(req.contains("authorization: Bearer fresh-jwt-2"));
                write_json_response(
                    &mut sock,
                    "200 OK",
                    r#"{"id":"u1","username":"alice","email":"a@b.c","display_name":"Alice","avatar_media_id":null}"#,
                )
                .await;
            }
            _ => unreachable!(),
        }
    }
}

#[tokio::test]
async fn http_client_auto_refreshes_once_on_401_unauthenticated_and_rotates_token() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let srv = tokio::spawn(serve_refresh_sequence(listener, Arc::clone(&refresh_calls)));

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-test-1"));
    secrets
        .set_secret(KEY_REFRESH_TOKEN, &SecretString::new("rt-old-1"))
        .expect("seed refresh");
    let client = HttpClient::new(
        &HttpClientConfig::new(format!("http://{addr}")),
        secrets.clone(),
    )
    .expect("http client");
    client.set_session_credentials(
        Some(SecretString::new("expired-jwt")),
        Some("dev-1".to_owned()),
    );

    // Act
    let profile = client.get_my_profile().await.expect("get_my_profile");
    srv.await.expect("srv join");

    // Assert
    assert_eq!(profile.username, "alice");
    assert_eq!(refresh_calls.load(Ordering::Relaxed), 1);
    assert_eq!(
        secrets
            .get_secret(KEY_REFRESH_TOKEN)
            .expect("read rotated")
            .expect("present")
            .expose(),
        "rt-rotated-2"
    );
}

#[tokio::test]
async fn http_client_never_retries_on_session_revoked_or_compromised_and_clears_secrets() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let total_hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&total_hits);

    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let _ = read_http_request(&mut sock).await;
        hits_srv.fetch_add(1, Ordering::Relaxed);
        write_json_response(
            &mut sock,
            "401 Unauthorized",
            r#"{"error_code":"SESSION_REVOKED","message":"revoked","request_id":"r2","retry_after_secs":null}"#,
        )
        .await;
    });

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-test-2"));
    secrets
        .set_secret(KEY_REFRESH_TOKEN, &SecretString::new("rt-secret"))
        .expect("seed refresh");
    let client = HttpClient::new(
        &HttpClientConfig::new(format!("http://{addr}")),
        secrets.clone(),
    )
    .expect("http client");
    client.set_session_credentials(
        Some(SecretString::new("jwt-revoked")),
        Some("dev-2".to_owned()),
    );

    // Act
    let err = client
        .list_blocked_users()
        .await
        .expect_err("must fail with SESSION_REVOKED");
    srv.await.expect("srv join");

    // Assert
    assert_eq!(err.code(), CoreErrorCode::SessionRevoked);
    assert_eq!(total_hits.load(Ordering::Relaxed), 1, "must not retry");
    assert!(
        secrets
            .get_secret(KEY_REFRESH_TOKEN)
            .expect("check cleared")
            .is_none()
    );
    assert!(client.current_access_token().is_none());
}

#[tokio::test]
async fn ensure_valid_access_token_refreshes_on_cold_start_and_expiry_single_flight() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let calls_srv = Arc::clone(&refresh_calls);
    let srv = tokio::spawn(async move {
        for idx in 1..=2_usize {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let req = read_http_request(&mut sock).await;
            assert!(req.starts_with("POST /api/v1/auth/refresh "));
            calls_srv.fetch_add(1, Ordering::Relaxed);
            let body = format!(
                r#"{{"access_token":"jwt-{idx}","access_expires_in_secs":900,"refresh_token":"rt-{idx}"}}"#
            );
            write_json_response(&mut sock, "200 OK", &body).await;
        }
    });

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-test-4"));
    secrets
        .set_secret(KEY_REFRESH_TOKEN, &SecretString::new("rt-cold-0"))
        .expect("seed refresh");
    let client = HttpClient::new(
        &HttpClientConfig::new(format!("http://{addr}")),
        secrets.clone(),
    )
    .expect("http client");
    client.set_session_credentials(None, Some("dev-cold".to_owned()));

    // Act: two concurrent cold-start calls share a single refresh; then expired TTL triggers refresh #2.
    let (tok_a, tok_b) = tokio::join!(
        client.ensure_valid_access_token(),
        client.ensure_valid_access_token()
    );
    let tok_a = tok_a.expect("cold token a");
    let tok_b = tok_b.expect("cold token b");
    client.set_access_token_with_ttl(SecretString::new("expired-immediately"), 0);
    let tok_c = client
        .ensure_valid_access_token()
        .await
        .expect("refreshed after expiry");
    srv.await.expect("srv join");

    // Assert
    assert_eq!(tok_a.expose(), "jwt-1");
    assert_eq!(tok_b.expose(), "jwt-1");
    assert_eq!(tok_c.expose(), "jwt-2");
    assert_eq!(refresh_calls.load(Ordering::Relaxed), 2);
}
