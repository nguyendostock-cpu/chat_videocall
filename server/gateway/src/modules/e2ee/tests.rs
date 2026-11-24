//! Unit tests for E2EE `PreKey` bundle signature verification, OPK quota/claim, Sender Keys,
//! block checks, and ciphertext message constraints (`US-033`, `WP-37`).

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Request, StatusCode, header};
use chrono::{TimeZone as _, Utc};
use ed25519_dalek::{Signer as _, SigningKey};
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
use chat_sync_engine::broker::InProcessBroker;

use crate::audit::{AuditAction, AuditLogger, InMemoryAuditSink};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::session::MokaSessionRevocationCache;

use super::{
    E2eeState, InMemoryE2eeRepository, MAX_E2EE_CIPHERTEXT_BYTES, encode_b64, router,
    validate_e2ee_message_constraints,
};

const NOW_UNIX: i64 = 1_760_000_000;

#[derive(Clone)]
struct TestState {
    e2ee: E2eeState,
    jwt: AuthJwtState,
}

impl FromRef<TestState> for E2eeState {
    fn from_ref(s: &TestState) -> Self {
        s.e2ee.clone()
    }
}

impl FromRef<TestState> for AuthJwtState {
    fn from_ref(s: &TestState) -> Self {
        s.jwt.clone()
    }
}

struct Harness {
    app: Router,
    repo: Arc<InMemoryE2eeRepository>,
    audit_sink: Arc<InMemoryAuditSink>,
    codec: Arc<Ed25519JwtCodec>,
}

fn build_harness() -> Harness {
    let now = Utc.timestamp_opt(NOW_UNIX, 0).unwrap();
    let clock = Arc::new(FixedClock::new(now));
    let codec = Arc::new(Ed25519JwtCodec::from_seed([0x51; 32], "gw", "client"));
    let jwt = AuthJwtState::new(
        Arc::clone(&codec),
        Arc::new(MokaSessionRevocationCache::default()),
        clock.clone(),
    );
    let repo = Arc::new(InMemoryE2eeRepository::new());
    let audit_sink = Arc::new(InMemoryAuditSink::default());
    let audit = Arc::new(AuditLogger::new(
        audit_sink.clone(),
        clock.clone(),
        [0x22; 32],
    ));
    let e2ee = E2eeState {
        repo: repo.clone(),
        broker: Arc::new(InProcessBroker::new(64)),
        rate_limiter: Arc::new(RateLimitState::new()),
        audit,
        clock,
    };
    let app = router::<TestState>().with_state(TestState { e2ee, jwt });
    Harness {
        app,
        repo,
        audit_sink,
        codec,
    }
}

impl Harness {
    fn token(&self, user_id: Uuid, device_id: Uuid) -> String {
        self.codec
            .issue_access_token(user_id, device_id, 1, NOW_UNIX, ACCESS_TOKEN_TTL_SECS)
            .unwrap()
            .expose()
            .clone()
    }
}

fn signed_bundle_payload(seed: u8, spk_key_id: u32, opk_range: std::ops::Range<u32>) -> Value {
    let sign_key = SigningKey::from_bytes(&[seed; 32]);
    let id_sign_pub = sign_key.verifying_key().to_bytes();
    let id_dh_pub = [seed.wrapping_add(1); 32];
    let spk_pub = [seed.wrapping_add(2); 32];

    let mut domain_msg = Vec::from(&b"chat-e2ee-v1-signed-prekey"[..]);
    domain_msg.extend_from_slice(&spk_key_id.to_be_bytes());
    domain_msg.extend_from_slice(&spk_pub);
    let sig = sign_key.sign(&domain_msg).to_bytes();

    let opks: Vec<Value> = opk_range
        .map(|id| {
            let mut pk = [0_u8; 32];
            pk[..4].copy_from_slice(&id.to_be_bytes());
            json!({ "key_id": id, "public_key_b64": encode_b64(&pk) })
        })
        .collect();

    json!({
        "identity_key_pub_b64": encode_b64(&id_sign_pub),
        "identity_dh_pub_b64": encode_b64(&id_dh_pub),
        "registration_id": 1001,
        "signed_prekey": {
            "key_id": spk_key_id,
            "public_key_b64": encode_b64(&spk_pub),
            "signature_b64": encode_b64(&sig),
        },
        "one_time_prekeys": opks,
    })
}

async fn send_json(
    app: &Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    let raw = match body {
        Some(v) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = app
        .clone()
        .oneshot(builder.body(raw).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024)
        .await
        .unwrap();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
    (status, parsed)
}

#[tokio::test]
async fn prekey_upload_signature_check_identity_rotation_audit_and_opk_quota() {
    let h = build_harness();
    let alice = Uuid::now_v7();
    let alice_dev = Uuid::now_v7();
    h.repo.register_device(alice, alice_dev).await;
    let tok = h.token(alice, alice_dev);

    // Invalid SPK signature -> 400
    let mut bad = signed_bundle_payload(7, 1, 1..3);
    bad["signed_prekey"]["signature_b64"] = json!(encode_b64(&[0xFF; 64]));
    let (s, _) = send_json(
        &h.app,
        "PUT",
        "/api/v1/e2ee/keys/prekey-bundle",
        &tok,
        Some(bad),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // Valid upload with 100 OPKs -> key_version 1
    let (s1, b1) = send_json(
        &h.app,
        "PUT",
        "/api/v1/e2ee/keys/prekey-bundle",
        &tok,
        Some(signed_bundle_payload(7, 1, 1..101)),
    )
    .await;
    assert_eq!(s1, StatusCode::OK);
    assert_eq!(b1["identity_key_version"], 1);
    assert_eq!(b1["available_one_time_prekeys"], 100);

    // Identity change + 100 more OPKs -> key_version 2 + AuditAction::E2eeIdentityKeyChanged
    let (s2, b2) = send_json(
        &h.app,
        "PUT",
        "/api/v1/e2ee/keys/prekey-bundle",
        &tok,
        Some(signed_bundle_payload(9, 2, 101..201)),
    )
    .await;
    assert_eq!(s2, StatusCode::OK);
    assert_eq!(b2["identity_key_version"], 2);
    assert_eq!(b2["available_one_time_prekeys"], 200);
    assert!(
        h.audit_sink
            .snapshot()
            .iter()
            .any(|e| e.action == AuditAction::E2eeIdentityKeyChanged)
    );

    // 201st unclaimed OPK -> 429 QUOTA_EXCEEDED
    let (s3, b3) = send_json(
        &h.app,
        "PUT",
        "/api/v1/e2ee/keys/prekey-bundle",
        &tok,
        Some(signed_bundle_payload(9, 2, 201..202)),
    )
    .await;
    assert_eq!(s3, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(b3["error_code"], "QUOTA_EXCEEDED");
}

#[tokio::test]
async fn fetch_bundle_claims_opk_once_blocks_peer_and_distributes_sender_keys() {
    let h = build_harness();
    let (alice, alice_dev) = (Uuid::now_v7(), Uuid::now_v7());
    let (bob, bob_dev) = (Uuid::now_v7(), Uuid::now_v7());
    let conv_id = Uuid::now_v7();
    h.repo.register_device(alice, alice_dev).await;
    h.repo.register_device(bob, bob_dev).await;
    h.repo.add_member(conv_id, alice).await;
    h.repo.add_member(conv_id, bob).await;

    let alice_tok = h.token(alice, alice_dev);
    let bob_tok = h.token(bob, bob_dev);

    // Bob uploads 1 OPK
    let (su, _) = send_json(
        &h.app,
        "PUT",
        "/api/v1/e2ee/keys/prekey-bundle",
        &bob_tok,
        Some(signed_bundle_payload(11, 1, 1..2)),
    )
    .await;
    assert_eq!(su, StatusCode::OK);

    // First fetch claims OPK #1, second fetch falls back to null
    let uri = format!("/api/v1/e2ee/users/{bob}/prekey-bundle");
    let (sf1, bf1) = send_json(&h.app, "GET", &uri, &alice_tok, None).await;
    assert_eq!(sf1, StatusCode::OK);
    assert_eq!(bf1["devices"][0]["one_time_prekey"]["key_id"], 1);

    let (sf2, bf2) = send_json(&h.app, "GET", &uri, &alice_tok, None).await;
    assert_eq!(sf2, StatusCode::OK);
    assert!(bf2["devices"][0]["one_time_prekey"].is_null());

    // Distribute Sender Key from Alice to Bob
    let sk_uri = format!("/api/v1/e2ee/conversations/{conv_id}/sender-keys");
    let (sd, bd) = send_json(
        &h.app,
        "POST",
        &sk_uri,
        &alice_tok,
        Some(json!({
            "key_generation": 1,
            "sframe_epoch": 2,
            "enable_e2ee": true,
            "enable_sframe": true,
            "distributions": [{
                "recipient_user_id": bob,
                "recipient_device_id": bob_dev,
                "encrypted_sender_key_b64": encode_b64(b"opaque-skd-ciphertext"),
            }]
        })),
    )
    .await;
    assert_eq!(sd, StatusCode::CREATED);
    assert_eq!(bd["stored_count"], 1);

    // Bob fetches his pending sender keys
    let (sg, bg) = send_json(&h.app, "GET", &sk_uri, &bob_tok, None).await;
    assert_eq!(sg, StatusCode::OK);
    assert_eq!(bg["e2ee_enabled"], true);
    assert_eq!(bg["sframe_enabled"], true);
    assert_eq!(bg["current_sframe_epoch"], 2);
    assert_eq!(bg["distributions"].as_array().unwrap().len(), 1);

    // Blocked peer cannot fetch prekey bundle
    h.repo.block_user(bob, alice).await;
    let (sb, _) = send_json(&h.app, "GET", &uri, &alice_tok, None).await;
    assert_eq!(sb, StatusCode::FORBIDDEN);
}

#[test]
fn message_e2ee_constraints_enforce_ciphertext_and_reject_plaintext_when_enabled() {
    assert!(validate_e2ee_message_constraints(true, "", &[1, 2, 3]).is_ok());
    assert!(validate_e2ee_message_constraints(true, "leak", &[1, 2, 3]).is_err());
    // Rejects plaintext body_text in E2EE rooms across all message types (TEXT and MEDIA captions)
    assert!(validate_e2ee_message_constraints(true, "plaintext", &[]).is_err());
    assert!(validate_e2ee_message_constraints(true, "media caption", &[]).is_err());
    assert!(validate_e2ee_message_constraints(true, "", &[]).is_ok());
    assert!(validate_e2ee_message_constraints(false, "plaintext", &[]).is_ok());
    let oversized = vec![0xAB; MAX_E2EE_CIPHERTEXT_BYTES + 1];
    assert!(validate_e2ee_message_constraints(true, "", &oversized).is_err());
}
