use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Request, StatusCode, header};
use chrono::{TimeZone, Utc};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::{SfuConfig, TurnServerConfig};
use chat_common::error::ErrorCode;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec, Redacted};
use chat_sfu_node::{
    SfuControlEnvelope, SfuControlOutcome, SfuEmittedEvent, SfuError, SfuHealthStatus,
    SfuMediaBackend, SfuRoomSpec, SfuRoomSummary,
};

use super::{
    CallJoinTokenSigner, CallsState, DEFAULT_SFU_TOKEN_AUDIENCE, DEFAULT_SFU_TOKEN_ISSUER,
    InMemoryCallMembershipChecker, IssueSfuTokenResponse, build_ice_servers_response,
    is_forbidden_turn_peer_ip, router, turn_hmac_sha1_base64,
};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::session::MokaSessionRevocationCache;

#[derive(Clone)]
struct TestState {
    calls: CallsState,
    jwt: AuthJwtState,
}

impl FromRef<TestState> for CallsState {
    fn from_ref(input: &TestState) -> Self {
        input.calls.clone()
    }
}

impl FromRef<TestState> for AuthJwtState {
    fn from_ref(input: &TestState) -> Self {
        input.jwt.clone()
    }
}

fn build_harness(secret: Option<&str>) -> (Router, String, Uuid, i64) {
    let now = Utc.with_ymd_and_hms(2026, 11, 23, 12, 0, 0).unwrap();
    let now_unix = now.timestamp();
    let clock: Arc<dyn chat_common::clock::Clock> = Arc::new(FixedClock::new(now));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [44_u8; 32],
        "chat-gateway",
        "chat-client",
    ));
    let jwt = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock),
    );
    let user_id = Uuid::now_v7();
    let token = jwt
        .jwt_codec
        .issue_access_token(user_id, Uuid::now_v7(), 1, now_unix, ACCESS_TOKEN_TTL_SECS)
        .unwrap()
        .expose()
        .clone();

    let turn_cfg = Arc::new(TurnServerConfig {
        shared_secret: secret.map(|s| Redacted::new(s.to_owned())),
        domain: "turn.chat.example.com".to_owned(),
        realm: "turn.chat.example.com".to_owned(),
        ttl_secs: 43_200,
        max_bps: 3_000_000,
    });
    let calls = CallsState::new(turn_cfg, Arc::new(RateLimitState::new()), clock);
    let app = router().with_state(TestState { calls, jwt });
    (app, token, user_id, now_unix)
}

#[test]
fn ssrf_guard_blocks_all_internal_and_special_ranges_and_allows_public_ips() {
    // Arrange
    let forbidden: &[IpAddr] = &[
        IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        IpAddr::V4(Ipv4Addr::new(0, 12, 34, 56)),
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(100, 127, 255, 254)),
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
        IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(172, 31, 255, 254)),
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::BROADCAST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        IpAddr::V6("fc00::1".parse().unwrap()),
        IpAddr::V6("fd12:3456:789a::1".parse().unwrap()),
        IpAddr::V6("fe80::1".parse().unwrap()),
        IpAddr::V6("ff02::1".parse().unwrap()),
        IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()),
        IpAddr::V6("::ffff:10.0.0.5".parse().unwrap()),
    ];
    let allowed: &[IpAddr] = &[
        IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
        IpAddr::V4(Ipv4Addr::new(100, 128, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(172, 32, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, 10)),
        IpAddr::V6("2606:4700:4700::1111".parse().unwrap()),
    ];

    // Act & Assert
    for ip in forbidden {
        assert!(
            is_forbidden_turn_peer_ip(*ip),
            "expected {ip} to be blocked"
        );
    }
    for ip in allowed {
        assert!(
            !is_forbidden_turn_peer_ip(*ip),
            "expected {ip} to be allowed"
        );
    }
}

#[test]
fn build_ice_servers_clamps_ttl_and_redacts_credential_in_debug() {
    // Arrange
    let cfg = TurnServerConfig {
        shared_secret: Some(Redacted::new("test-turn-secret".to_owned())),
        domain: "turn.example.org".to_owned(),
        realm: "turn.example.org".to_owned(),
        ttl_secs: 3_600, // below 43_200 -> clamped to 43_200
        max_bps: 3_000_000,
    };
    let uid = Uuid::now_v7();

    // Act
    let resp = build_ice_servers_response(&cfg, uid, 1_700_000_000).unwrap();

    // Assert
    assert_eq!(resp.ttl_secs, 43_200);
    assert_eq!(resp.ice_servers.len(), 2);
    assert_eq!(resp.ice_servers[0].urls, vec!["stun:turn.example.org:3478"]);
    assert_eq!(
        resp.ice_servers[1].urls,
        vec![
            "turn:turn.example.org:3478?transport=udp",
            "turn:turn.example.org:3478?transport=tcp",
            "turns:turn.example.org:443?transport=tcp",
        ]
    );
    let expected_user = format!("1700043200:{uid}");
    assert_eq!(
        resp.ice_servers[1].username.as_deref(),
        Some(expected_user.as_str())
    );
    let expected_cred = turn_hmac_sha1_base64("test-turn-secret", &expected_user);
    assert_eq!(
        resp.ice_servers[1].credential.as_deref(),
        Some(expected_cred.as_str())
    );
    let dbg_out = format!("{resp:?}");
    assert!(!dbg_out.contains(&expected_cred));
    assert!(dbg_out.contains("[REDACTED]"));

    let missing_secret_cfg = TurnServerConfig::default();
    let err = build_ice_servers_response(&missing_secret_cfg, uid, 1_700_000_000).unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::ServiceUnavailable);
}

#[tokio::test]
async fn get_ice_servers_returns_valid_credentials_and_enforces_10_per_min_gcra() {
    // Arrange
    let (app, token, user_id, now_unix) = build_harness(Some("prod-turn-secret-123"));

    // Act: first request succeeds and verifies HMAC
    let req = Request::builder()
        .uri("/api/v1/calls/ice-servers")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();

    // Assert
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["ttl_secs"], 43_200);
    let expected_username = format!("{}:{user_id}", now_unix + 43_200);
    assert_eq!(body["ice_servers"][1]["username"], expected_username);
    assert_eq!(
        body["ice_servers"][1]["credential"],
        turn_hmac_sha1_base64("prod-turn-secret-123", &expected_username)
    );

    // Act: consume remaining 9 tokens, 11th request hits 429 RATE_LIMITED
    for _ in 0..9 {
        let r = Request::builder()
            .uri("/api/v1/calls/ice-servers")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(r).await.unwrap().status(),
            StatusCode::OK
        );
    }
    let throttled_req = Request::builder()
        .uri("/api/v1/calls/ice-servers")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let throttled = app.oneshot(throttled_req).await.unwrap();
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[derive(Debug, Default)]
struct MockSfuBackend {
    rooms: StdMutex<HashMap<String, SfuRoomSummary>>,
}

impl MockSfuBackend {
    fn set_room(&self, room_id: &str, participant_count: usize) {
        self.rooms.lock().unwrap().insert(
            room_id.to_owned(),
            SfuRoomSummary {
                room_id: room_id.to_owned(),
                participant_count,
                active_producers: 0,
                worker_id: 0,
                created_at_unix_secs: 1_760_000_000,
            },
        );
    }
}

#[async_trait]
impl SfuMediaBackend for MockSfuBackend {
    async fn health_check(&self) -> Result<SfuHealthStatus, SfuError> {
        Ok(SfuHealthStatus {
            healthy: true,
            active_workers: 2,
            active_rooms: self.rooms.lock().unwrap().len(),
            active_participants: 0,
        })
    }

    async fn allocate_room(&self, spec: SfuRoomSpec) -> Result<SfuRoomSummary, SfuError> {
        let mut guard = self.rooms.lock().unwrap();
        if guard.len() >= 10 {
            return Err(SfuError::MaxRoomsReached { max_rooms: 10 });
        }
        let summary = SfuRoomSummary {
            room_id: spec.room_id.clone(),
            participant_count: 0,
            active_producers: 0,
            worker_id: 0,
            created_at_unix_secs: spec.created_at_unix_secs,
        };
        guard.insert(spec.room_id, summary.clone());
        Ok(summary)
    }

    async fn handle_control(
        &self,
        _cmd: SfuControlEnvelope,
    ) -> Result<SfuControlOutcome, SfuError> {
        Err(SfuError::BackendUnavailable {
            reason: "unused in REST token unit tests".to_owned(),
        })
    }

    async fn kick_participant(
        &self,
        _room_id: &str,
        _user_id: Uuid,
    ) -> Result<Vec<SfuEmittedEvent>, SfuError> {
        Ok(Vec::new())
    }

    async fn close_room(&self, room_id: &str) -> Result<(), SfuError> {
        self.rooms.lock().unwrap().remove(room_id);
        Ok(())
    }

    async fn reap_empty_rooms(
        &self,
        _now_unix_secs: i64,
        _empty_timeout_secs: u64,
    ) -> Result<Vec<String>, SfuError> {
        Ok(Vec::new())
    }

    async fn list_rooms(&self) -> Result<Vec<SfuRoomSummary>, SfuError> {
        Ok(self.rooms.lock().unwrap().values().cloned().collect())
    }
}

struct SfuTestHarness {
    app: Router,
    token: String,
    user_id: Uuid,
    device_id: Uuid,
    now_unix: i64,
    membership: Arc<InMemoryCallMembershipChecker>,
    backend: Arc<MockSfuBackend>,
    signer: Arc<CallJoinTokenSigner>,
}

fn build_sfu_harness() -> SfuTestHarness {
    let now = Utc.with_ymd_and_hms(2026, 11, 23, 12, 0, 0).unwrap();
    let now_unix = now.timestamp();
    let clock: Arc<dyn chat_common::clock::Clock> = Arc::new(FixedClock::new(now));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [44_u8; 32],
        "chat-gateway",
        "chat-client",
    ));
    let jwt = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock),
    );
    let user_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let token = jwt
        .jwt_codec
        .issue_access_token(user_id, device_id, 1, now_unix, ACCESS_TOKEN_TTL_SECS)
        .unwrap()
        .expose()
        .clone();

    let membership = Arc::new(InMemoryCallMembershipChecker::new());
    let backend = Arc::new(MockSfuBackend::default());
    let signer = Arc::new(CallJoinTokenSigner::from_seed(
        [77_u8; 32],
        DEFAULT_SFU_TOKEN_ISSUER,
        DEFAULT_SFU_TOKEN_AUDIENCE,
    ));
    let sfu_cfg = Arc::new(SfuConfig {
        enabled: true,
        signaling_endpoint: "wss://chat.example.com/v1/ws".to_owned(),
        join_token_ttl_secs: 300,
        ..SfuConfig::default()
    });
    let calls = CallsState::new(
        Arc::new(TurnServerConfig::default()),
        Arc::new(RateLimitState::new()),
        clock,
    )
    .with_sfu(
        sfu_cfg,
        Arc::clone(&membership) as Arc<dyn super::CallMembershipChecker>,
        Some(Arc::clone(&backend) as Arc<dyn SfuMediaBackend>),
        Arc::clone(&signer),
    );
    let app = router().with_state(TestState { calls, jwt });
    SfuTestHarness {
        app,
        token,
        user_id,
        device_id,
        now_unix,
        membership,
        backend,
        signer,
    }
}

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
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(ok_resp.into_body(), 16 * 1024)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["room_id"], "sfu-group-call-1");
    assert_eq!(body["sfu_endpoint"], "wss://chat.example.com/v1/ws");
    assert_eq!(body["expires_in_secs"], 300);

    let join_token = body["call_join_token"].as_str().unwrap();
    let verifier = h.signer.to_verifier().unwrap();
    let claims = verifier
        .verify_join_token(join_token, "sfu-group-call-1", h.now_unix + 10)
        .expect("token must verify with SfuTokenVerifier");
    assert_eq!(claims.sub, h.user_id);
    assert_eq!(claims.did, h.device_id);
    assert!(claims.can_publish);
    assert!(!claims.can_screen_share);
    assert_eq!(claims.exp - claims.iat, 300);

    let dto = IssueSfuTokenResponse {
        room_id: "sfu-group-call-1".to_owned(),
        sfu_endpoint: "wss://chat.example.com/v1/ws".to_owned(),
        call_join_token: join_token.to_owned(),
        expires_in_secs: 300,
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
    h.backend.set_room("sfu-full-room", 16);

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

    // Act 2: Remaining 19 tokens succeed (total 20 in bucket), 21st hits 429 RATE_LIMITED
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
