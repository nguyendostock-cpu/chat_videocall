//! Unit tests for `POST /api/v1/calls/{call_id}/sfu-token` RBAC, `EdDSA` claims, capacity 16, and GCRA.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

use super::super::IssueSfuTokenResponse;
use super::fixtures::build_sfu_harness;

#[tokio::test]
async fn issue_sfu_token_verifies_membership_signs_eddsa_claims_and_redacts_debug() {
    // Arrange
    let h = build_sfu_harness();
    let conv_id = Uuid::now_v7();
    let foreign_conv_id = Uuid::now_v7();
    h.membership.add_member(conv_id, h.user_id, "GROUP").await;

    // Act 1: Non-member rejected with 403 FORBIDDEN
    let forbidden_request = Request::builder()
        .method("POST")
        .uri(format!("/api/v1/calls/{foreign_conv_id}/sfu-token"))
        .header(header::AUTHORIZATION, format!("Bearer {}", h.token))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "conversation_id": foreign_conv_id }).to_string(),
        ))
        .unwrap();
    let forbidden_resp = h.app.clone().oneshot(forbidden_request).await.unwrap();
    assert_eq!(forbidden_resp.status(), StatusCode::FORBIDDEN);

    // Act 2: Member receives valid Ed25519 CallJoinToken (TTL clamped <= 300s)
    let ok_request = Request::builder()
        .method("POST")
        .uri("/api/v1/calls/group-call-1/sfu-token")
        .header(header::AUTHORIZATION, format!("Bearer {}", h.token))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({
                "conversation_id": conv_id,
                "can_publish": true,
                "can_screen_share": false,
                "ttl_secs": 900
            })
            .to_string(),
        ))
        .unwrap();
    let ok_resp = h.app.oneshot(ok_request).await.unwrap();

    // Assert
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(ok_resp.into_body(), 16 * 1024)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let expected_room = format!("sfu-{conv_id}-group-call-1");
    assert_eq!(body["room_id"], expected_room);
    assert_eq!(body["sfu_endpoint"], "wss://chat.example.com/v1/ws");
    assert_eq!(body["expires_in_secs"], 300);

    let join_token = body["call_join_token"].as_str().unwrap();
    let verifier = h.signer.to_verifier().unwrap();
    let claims = verifier
        .verify_join_token(join_token, &expected_room, h.now_unix + 10)
        .expect("token must verify with SfuTokenVerifier");
    assert_eq!(claims.sub, h.user_id);
    assert_eq!(claims.did, h.device_id);
    assert!(claims.can_publish);
    assert!(!claims.can_screen_share);
    assert_eq!(claims.exp - claims.iat, 300);

    assert_join_token_debug_redacted(expected_room, join_token);
}

fn assert_join_token_debug_redacted(room_id: String, join_token: &str) {
    let dto = IssueSfuTokenResponse {
        room_id,
        sfu_endpoint: "wss://chat.example.com/v1/ws".to_owned(),
        call_join_token: join_token.to_owned(),
        expires_in_secs: 300,
        can_publish: Some(true),
        can_screen_share: Some(false),
        region: None,
        failover_applied: false,
        fallback_sfu_endpoints: Vec::new(),
        sframe_required: false,
    };
    let dbg = format!("{dto:?}");
    assert!(!dbg.contains(join_token));
    assert!(dbg.contains("[REDACTED]"));
}

#[tokio::test]
async fn issue_sfu_token_enforces_capacity_16_and_gcra_20_per_min() {
    // Arrange
    let h = build_sfu_harness();
    let conv_id = Uuid::now_v7();
    h.membership.add_member(conv_id, h.user_id, "GROUP").await;
    h.backend
        .set_room(&format!("sfu-{conv_id}-full-room"), conv_id, 16);

    // Act 1: 17th participant rejected with 409 ROOM_CAPACITY_REACHED
    let full_request = Request::builder()
        .method("POST")
        .uri("/api/v1/calls/full-room/sfu-token")
        .header(header::AUTHORIZATION, format!("Bearer {}", h.token))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "conversation_id": conv_id }).to_string(),
        ))
        .unwrap();
    let full_resp = h.app.clone().oneshot(full_request).await.unwrap();
    assert_eq!(full_resp.status(), StatusCode::CONFLICT);
    let full_bytes = axum::body::to_bytes(full_resp.into_body(), 16 * 1024)
        .await
        .unwrap();
    let full_json: Value = serde_json::from_slice(&full_bytes).unwrap();
    assert_eq!(full_json["error_code"], "ROOM_CAPACITY_REACHED");

    // Act & Assert 2: Remaining 19 tokens succeed (total 20 in bucket), 21st hits 429 RATE_LIMITED
    for idx in 1..20 {
        let req = Request::builder()
            .method("POST")
            .uri(format!("/api/v1/calls/{conv_id}/sfu-token"))
            .header(header::AUTHORIZATION, format!("Bearer {}", h.token))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let resp = h.app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "failed on attempt {idx}");
    }
    let throttled_request = Request::builder()
        .method("POST")
        .uri(format!("/api/v1/calls/{conv_id}/sfu-token"))
        .header(header::AUTHORIZATION, format!("Bearer {}", h.token))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let throttled_resp = h.app.oneshot(throttled_request).await.unwrap();
    assert_eq!(throttled_resp.status(), StatusCode::TOO_MANY_REQUESTS);
}

async fn post_sfu_token_status(
    app: axum::Router,
    uri: &str,
    bearer: &str,
    payload: Value,
) -> StatusCode {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {bearer}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap();
    app.oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn issue_sfu_token_blocks_cross_conversation_hijack_squatting_and_revoked_member() {
    let h = build_sfu_harness();
    let victim_conv = Uuid::now_v7();
    let evil_conv = Uuid::now_v7();
    h.membership.add_member(evil_conv, h.user_id, "GROUP").await;
    h.backend.set_room("sfu-up-p2p-victim-1", victim_conv, 2);

    let hijack = json!({ "conversation_id": evil_conv, "room_id": "sfu-up-p2p-victim-1" });
    assert_eq!(
        post_sfu_token_status(h.app.clone(), "/api/v1/calls/c/sfu-token", &h.token, hijack).await,
        StatusCode::FORBIDDEN
    );

    let squat = json!({ "conversation_id": evil_conv, "room_id": format!("sfu-{victim_conv}") });
    assert_eq!(
        post_sfu_token_status(h.app.clone(), "/api/v1/calls/c/sfu-token", &h.token, squat).await,
        StatusCode::FORBIDDEN
    );

    h.backend.set_room("sfu-up-p2p-own-1", evil_conv, 2);
    let own_mbb = json!({ "conversation_id": evil_conv, "room_id": "sfu-up-p2p-own-1" });
    assert_eq!(
        post_sfu_token_status(
            h.app.clone(),
            "/api/v1/calls/p/sfu-token",
            &h.token,
            own_mbb
        )
        .await,
        StatusCode::OK
    );

    h.backend.revoke_member(evil_conv, h.user_id);
    let uri = format!("/api/v1/calls/{evil_conv}/sfu-token");
    assert_eq!(
        post_sfu_token_status(h.app, &uri, &h.token, json!({})).await,
        StatusCode::FORBIDDEN
    );
}
