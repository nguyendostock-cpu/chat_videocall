//! REST endpoint integration unit tests for `HRK-G2-03`, Phase 2 safety/ICE, and Phase 3 SFU tokens.

use std::sync::Arc;

use tokio::net::TcpListener;

use crate::secrets::{KEY_REFRESH_TOKEN, KeyringSecretStore, SecretStore as _, SecretString};
use crate::transport::CoreErrorCode;

use super::super::{
    CreateInviteRequest, DeleteAccountRequest, HttpClient, HttpClientConfig, IssueSfuTokenRequest,
    ReportAbuseRequest, UpdateConversationRequest, UpdateMyProfileRequest, UpdatePushTokensRequest,
};
use super::fixtures::{read_http_request, write_empty_response, write_json_response};

#[tokio::test]
async fn http_client_supports_hrk_g2_03_endpoints_and_maps_error_codes() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_hrk_g2_03_mock(listener));

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-test-3"));
    let client =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    client.set_session_credentials(
        Some(SecretString::new("valid-jwt")),
        Some("dev-3".to_owned()),
    );

    // Act
    let cfg = client.get_auth_config().await.expect("auth config");
    let prof = client
        .update_my_profile(&UpdateMyProfileRequest {
            display_name: Some("Alice Updated".to_owned()),
            avatar_media_id: Some("av1".to_owned()),
        })
        .await
        .expect("update profile");
    let invite = client
        .create_invite(&CreateInviteRequest {
            invite_type: "GROUP_JOIN".to_owned(),
            conversation_id: Some("c1".to_owned()),
            max_uses: Some(5),
            expires_in_hours: 24,
        })
        .await
        .expect("create invite");
    let redeemed = client.redeem_invite(&invite.code).await.expect("redeem");
    let details = client
        .get_conversation_details("c1")
        .await
        .expect("details");
    let updated = client
        .update_conversation(
            "c1",
            &UpdateConversationRequest {
                title: Some("Team Renamed".to_owned()),
                avatar_media_id: None,
            },
        )
        .await
        .expect("update conv");
    let added = client
        .add_conversation_members("c1", vec!["u2".to_owned()])
        .await
        .expect("add members");
    srv.await.expect("srv join");

    // Assert
    assert!(!cfg.allow_public_signup);
    assert_eq!(prof.display_name, "Alice Updated");
    assert_eq!(invite.code, "INV123");
    assert_eq!(redeemed.conversation_id, "c1");
    assert_eq!(details.members.len(), 1);
    assert_eq!(updated.title.as_deref(), Some("Team Renamed"));
    assert_eq!(added.members.len(), 2);
}

#[tokio::test]
async fn http_client_supports_phase2_ice_push_report_and_delete_account() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_phase2_endpoints_mock(listener));
    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-phase2"));
    secrets
        .set_secret(KEY_REFRESH_TOKEN, &SecretString::new("rt-p2"))
        .expect("seed refresh");
    let client = HttpClient::new(
        &HttpClientConfig::new(format!("http://{addr}")),
        secrets.clone(),
    )
    .expect("http");
    client.set_session_credentials(Some(SecretString::new("jwt-p2")), Some("dev-p2".to_owned()));

    let push_req = UpdatePushTokensRequest {
        push_token: Some("fcm-tok-1".to_owned()),
        voip_push_token: Some("voip-tok-1".to_owned()),
    };
    let report_req = ReportAbuseRequest {
        target_user_id: Some("u-bad".to_owned()),
        conversation_id: Some("c-1".to_owned()),
        message_id: None,
        reason_code: "HARASSMENT".to_owned(),
        details: Some("private-user-details".to_owned()),
    };
    let ok_del = DeleteAccountRequest {
        current_password: "real-pw-123".to_owned(),
    };

    // Act
    let ice = client.get_ice_servers().await.expect("get_ice_servers");
    client.update_push_token(&push_req).await.expect("push");
    let rep = client.report_abuse(&report_req).await.expect("report");
    let del_err = client
        .delete_account(&DeleteAccountRequest {
            current_password: "wrong-pw".to_owned(),
        })
        .await
        .expect_err("wrong password must fail");
    let still_logged_in = client.current_access_token().is_some();
    client.delete_account(&ok_del).await.expect("delete ok");
    srv.await.expect("srv join");

    // Assert
    assert_eq!((ice.ttl_secs, ice.ice_servers.len()), (43_200, 2));
    assert_eq!(
        (rep.report_id.as_str(), rep.status.as_str()),
        ("rep-001", "OPEN")
    );
    assert_eq!(del_err.code(), CoreErrorCode::Forbidden);
    assert!(still_logged_in && client.current_access_token().is_none());
    assert!(
        secrets
            .get_secret(KEY_REFRESH_TOKEN)
            .expect("secret")
            .is_none()
    );
    assert!(!format!("{ice:?}").contains("hmac-secret-val"));
    assert!(!format!("{report_req:?}").contains("private-user-details"));
    assert!(!format!("{ok_del:?}").contains("real-pw-123"));
}

#[tokio::test]
async fn http_client_issue_sfu_token_redacts_debug_and_handles_capacity_and_ttl() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_sfu_token_mock(listener));

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-sfu-token"));
    let client =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    client.set_session_credentials(
        Some(SecretString::new("jwt-sfu")),
        Some("dev-sfu".to_owned()),
    );
    let req = IssueSfuTokenRequest {
        conversation_id: Some("conv-1".to_owned()),
        room_id: None,
        invite_user_ids: vec!["u-3".to_owned()],
    };

    // Act
    let ok_resp = client
        .issue_sfu_token("call-sfu-1", &req)
        .await
        .expect("issue sfu token");
    let cap_err = client
        .issue_sfu_token("call-sfu-1", &req)
        .await
        .expect_err("capacity reached");
    let ttl_err = client
        .issue_sfu_token("call-sfu-1", &req)
        .await
        .expect_err("ttl > 300s rejected");
    let bad_id_err = client
        .issue_sfu_token("../bad", &req)
        .await
        .expect_err("path traversal rejected");
    srv.await.expect("srv join");

    // Assert
    assert_eq!(ok_resp.room_id, "room-sfu-1");
    assert_eq!(ok_resp.expires_in_secs, 300);
    assert_eq!(ok_resp.can_publish, Some(true));
    assert_eq!(ok_resp.can_screen_share, Some(true));
    assert!(!format!("{ok_resp:?}").contains("eddsa-secret-join-jwt"));
    assert!(format!("{ok_resp:?}").contains("[REDACTED]"));
    assert_eq!(cap_err.code(), CoreErrorCode::RoomCapacityReached);
    assert_eq!(ttl_err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(bad_id_err.code(), CoreErrorCode::InvalidInput);
}

async fn serve_hrk_g2_03_mock(listener: TcpListener) {
    for _ in 0..7_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let req = read_http_request(&mut sock).await;
        let (status, body) = route_hrk_g2_03_mock(&req);
        write_json_response(&mut sock, status, body).await;
    }
}

fn route_hrk_g2_03_mock(req: &str) -> (&'static str, &'static str) {
    if req.starts_with("GET /api/v1/auth/config ") {
        (
            "200 OK",
            r#"{"allow_public_signup":false,"max_attachment_bytes":26214400,"max_text_bytes":16384}"#,
        )
    } else if req.starts_with("PATCH /api/v1/users/me ") {
        (
            "200 OK",
            r#"{"id":"u1","username":"alice","display_name":"Alice Updated","avatar_media_id":"av1"}"#,
        )
    } else if req.starts_with("POST /api/v1/invites ") {
        (
            "201 Created",
            r#"{"code":"INV123","invite_type":"GROUP_JOIN","conversation_id":"c1","expires_at":"2026-11-23T00:00:00Z"}"#,
        )
    } else if req.starts_with("POST /api/v1/invites/INV123/redeem ") {
        ("200 OK", r#"{"conversation_id":"c1","conv_type":"GROUP"}"#)
    } else if req.starts_with("GET /api/v1/conversations/c1 ") {
        (
            "200 OK",
            r#"{"id":"c1","conv_type":"GROUP","title":"Team","members":[{"user_id":"u1","role":"OWNER"}]}"#,
        )
    } else if req.starts_with("PATCH /api/v1/conversations/c1 ") {
        (
            "200 OK",
            r#"{"id":"c1","conv_type":"GROUP","title":"Team Renamed"}"#,
        )
    } else if req.starts_with("POST /api/v1/conversations/c1/members ") {
        (
            "200 OK",
            r#"{"id":"c1","conv_type":"GROUP","title":"Team Renamed","members":[{"user_id":"u1","role":"OWNER"},{"user_id":"u2","role":"MEMBER"}]}"#,
        )
    } else {
        assert_eq!(req, "", "unexpected HTTP request in HRK-G2-03 mock");
        ("500 Internal Server Error", "{}")
    }
}

fn route_phase2_mock(step: usize, req: &str) -> (&'static str, Option<&'static str>) {
    let expected = [
        "GET /api/v1/calls/ice-servers ",
        "PUT /api/v1/devices/current/push-token ",
        "POST /api/v1/reports ",
        "DELETE /api/v1/users/me ",
        "DELETE /api/v1/users/me ",
    ];
    assert!(
        req.starts_with(expected[step]),
        "unexpected step {step}: {req}"
    );
    match step {
        0 => (
            "200 OK",
            Some(
                r#"{"ttl_secs":43200,"ice_servers":[{"urls":["stun:turn.example.com:3478"]},{"urls":["turns:turn.example.com:443?transport=tcp"],"username":"1700043200:u1","credential":"hmac-secret-val"}]}"#,
            ),
        ),
        1 | 4 => ("204 No Content", None),
        2 => (
            "201 Created",
            Some(r#"{"report_id":"rep-001","status":"OPEN"}"#),
        ),
        _ => (
            "403 Forbidden",
            Some(r#"{"error_code":"FORBIDDEN","message":"wrong password"}"#),
        ),
    }
}

async fn serve_phase2_endpoints_mock(listener: TcpListener) {
    for step in 0..5_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let req = read_http_request(&mut sock).await;
        match route_phase2_mock(step, &req) {
            (status, Some(body)) => write_json_response(&mut sock, status, body).await,
            (status, None) => write_empty_response(&mut sock, status).await,
        }
    }
}

async fn serve_sfu_token_mock(listener: TcpListener) {
    let responses = [
        (
            "200 OK",
            r#"{"room_id":"room-sfu-1","sfu_endpoint":"wss://sfu.example","call_join_token":"eddsa-secret-join-jwt","expires_in_secs":300,"can_publish":true,"can_screen_share":true}"#,
        ),
        (
            "409 Conflict",
            r#"{"error_code":"ROOM_CAPACITY_REACHED","message":"max 16 participants"}"#,
        ),
        (
            "200 OK",
            r#"{"room_id":"room-sfu-1","sfu_endpoint":"wss://sfu.example","call_join_token":"bad-long-ttl","expires_in_secs":301}"#,
        ),
    ];
    for (step, (status, body)) in responses.into_iter().enumerate() {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let req = read_http_request(&mut sock).await;
        assert!(
            req.starts_with("POST /api/v1/calls/call-sfu-1/sfu-token "),
            "unexpected request at step {step}: {req}"
        );
        write_json_response(&mut sock, status, body).await;
    }
}

#[tokio::test]
async fn http_client_media_presign_sends_thumbnail_sha256_and_download_parses_hashes() {
    use super::super::{MediaUsageScope, PresignMediaUploadRequest};

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(async move {
        let (mut s1, _) = listener.accept().await.expect("accept 1");
        let req1 = read_http_request(&mut s1).await;
        assert!(req1.contains("\"thumbnail_sha256_hex\":\"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\""));
        assert!(
            req1.to_ascii_lowercase()
                .contains("idempotency-key: idem-media-1")
        );
        write_json_response(
            &mut s1,
            "201 Created",
            r#"{"media_id":"m-1","storage_backend":"LOCAL_FS","upload_method":"PUT","upload_url":"http://127.0.0.1/up","required_headers":{},"thumbnail_upload_url":null,"thumbnail_required_headers":null,"expires_at":"2026-12-01T00:00:00Z"}"#,
        )
        .await;

        let (mut s2, _) = listener.accept().await.expect("accept 2");
        let _req2 = read_http_request(&mut s2).await;
        write_json_response(
            &mut s2,
            "200 OK",
            r#"{"download_url":"http://127.0.0.1/dl","thumbnail_download_url":"http://127.0.0.1/th","detected_mime":"image/jpeg","file_name":"a.jpg","actual_size_bytes":123,"sha256_hex":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","thumbnail_sha256_hex":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","is_encrypted":true}"#,
        )
        .await;
    });

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("http-media-sha"));
    let client =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    client.set_session_credentials(Some(SecretString::new("jwt-m")), Some("dev-m".to_owned()));

    let presign = client
        .presign_media_upload(
            &PresignMediaUploadRequest {
                usage_scope: MediaUsageScope::Message,
                conversation_id: Some("c-1".to_owned()),
                file_name: "a.jpg".to_owned(),
                declared_size_bytes: 123,
                media_kind: "IMAGE".to_owned(),
                sha256_hex: "a".repeat(64),
                width: Some(100),
                height: Some(80),
                has_thumbnail: true,
                thumbnail_size_bytes: Some(45),
                thumbnail_sha256_hex: Some("b".repeat(64)),
                is_encrypted: false,
            },
            "idem-media-1",
        )
        .await
        .expect("presign ok");
    let dl = client.get_media_download_url("m-1").await.expect("dl ok");
    srv.await.expect("srv join");

    assert_eq!(presign.media_id, "m-1");
    assert!(presign.thumbnail_required_headers.is_empty());
    assert_eq!(dl.sha256_hex.as_deref(), Some("a".repeat(64).as_str()));
    assert_eq!(
        dl.thumbnail_sha256_hex.as_deref(),
        Some("b".repeat(64).as_str())
    );
    assert!(dl.is_encrypted);
}
