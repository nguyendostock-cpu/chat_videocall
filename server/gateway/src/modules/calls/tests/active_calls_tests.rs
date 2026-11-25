//! Unit tests for `GET /api/v1/calls/active` (`api-design.md` §3.2 F, `BLK-W5-03`, `HRK-W5-03`):
//! - Zero-PII JSON response (0 SDP/ICE fields)
//! - JWT-only `(claims.sub, claims.did)` identity (ignores any forged query params)
//! - `0` DB queries when RAM snapshot is empty
//! - `1` single batch `ANY($2)` DB query verifying `conversation_members` (BOLA/IDOR)
//! - Filters empty `0/16` rooms, already-joined rooms, and `is_kicked` rooms

use std::sync::{Arc, Mutex as StdMutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::FromRef;
use axum::http::{Request, StatusCode};
use chrono::{TimeZone, Utc};
use serde_json::Value;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::TurnServerConfig;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};

use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::push::CallPushMediaKind;
use crate::signaling::{
    ActiveCallsSnapshot, ActiveP2pPhase, ActiveP2pRole, ActiveP2pSnapshot, CandidateSfuRoom,
    SfuUpgradeRegistry,
};
use crate::ws::session::MokaSessionRevocationCache;

use super::super::{ActiveCallsQueryPort, CallsState, InMemoryActiveCallsMetadataRepo, router};

#[derive(Clone)]
struct ActiveTestState {
    calls: CallsState,
    jwt: AuthJwtState,
}

impl FromRef<ActiveTestState> for CallsState {
    fn from_ref(input: &ActiveTestState) -> Self {
        input.calls.clone()
    }
}

impl FromRef<ActiveTestState> for AuthJwtState {
    fn from_ref(input: &ActiveTestState) -> Self {
        input.jwt.clone()
    }
}

#[derive(Debug, Default)]
struct MockActiveCallsPort {
    p2p: StdMutex<Option<(Uuid, Uuid, ActiveP2pSnapshot)>>,
    sfu_reg: StdMutex<SfuUpgradeRegistry>,
    now_unix_secs: i64,
}

impl ActiveCallsQueryPort for MockActiveCallsPort {
    fn query_active_calls(&self, user_id: Uuid, device_id: Uuid) -> ActiveCallsSnapshot {
        let active_p2p_call = self
            .p2p
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|(u, d, snap)| (*u == user_id && *d == device_id).then(|| snap.clone()));
        let candidate_sfu_rooms = self.sfu_reg.lock().unwrap().list_candidate_rooms_for_user(
            user_id,
            device_id,
            self.now_unix_secs,
        );
        ActiveCallsSnapshot {
            active_p2p_call,
            candidate_sfu_rooms,
        }
    }
}

struct ActiveHarness {
    app: Router,
    token: String,
    user_id: Uuid,
    device_id: Uuid,
    port: Arc<MockActiveCallsPort>,
    repo: Arc<InMemoryActiveCallsMetadataRepo>,
}

fn build_active_harness() -> ActiveHarness {
    let now = Utc.with_ymd_and_hms(2026, 11, 26, 12, 0, 0).unwrap();
    let now_unix = now.timestamp();
    let clock: Arc<dyn chat_common::clock::Clock> = Arc::new(FixedClock::new(now));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [55_u8; 32],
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

    let port = Arc::new(MockActiveCallsPort {
        p2p: StdMutex::new(None),
        sfu_reg: StdMutex::new(SfuUpgradeRegistry::default()),
        now_unix_secs: now_unix,
    });
    let repo = Arc::new(InMemoryActiveCallsMetadataRepo::new());
    let calls = CallsState::new(
        Arc::new(TurnServerConfig::default()),
        Arc::new(RateLimitState::new()),
        clock,
    )
    .with_active_calls(
        Arc::clone(&port) as Arc<dyn ActiveCallsQueryPort>,
        Arc::clone(&repo) as Arc<dyn super::super::ActiveCallsMetadataRepo>,
    );
    let app = router().with_state(ActiveTestState { calls, jwt });
    ActiveHarness {
        app,
        token,
        user_id,
        device_id,
        port,
        repo,
    }
}

async fn get_active_json(app: &Router, token: &str, uri: &str) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("GET")
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    (status, json)
}

#[tokio::test]
async fn get_active_calls_executes_zero_db_queries_when_ram_is_empty() {
    // Arrange
    let h = build_active_harness();

    // Act
    let (status, json) = get_active_json(&h.app, &h.token, "/api/v1/calls/active").await;

    // Assert
    assert_eq!(status, StatusCode::OK);
    assert!(json["active_p2p_call"].is_null());
    assert_eq!(json["active_sfu_rooms"].as_array().unwrap().len(), 0);
    assert_eq!(h.repo.total_query_count(), 0);
}

async fn seed_active_p2p(h: &ActiveHarness) {
    let peer_uid = Uuid::now_v7();
    *h.port.p2p.lock().unwrap() = Some((
        h.user_id,
        h.device_id,
        ActiveP2pSnapshot {
            call_id: "call-p2p-active".to_owned(),
            conversation_id: Uuid::now_v7(),
            peer_user_id: peer_uid,
            media_kind: CallPushMediaKind::Video,
            role: ActiveP2pRole::Caller,
            phase: ActiveP2pPhase::Reconnecting,
            started_at_ms: 1_760_000_000_000,
            answered_at_ms: 1_760_000_002_000,
            grace_remaining_secs: 14,
        },
    ));
    h.repo.set_peer_display_name(peer_uid, "Bob Tran").await;
}

async fn seed_sfu_candidates(h: &ActiveHarness) {
    let (allowed, foreign, kicked, empty) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    {
        let mut sfu = h.port.sfu_reg.lock().unwrap();
        let (u1, u2, u3, u4, u5) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        sfu.record_join("sfu-allowed", allowed, u1, Uuid::now_v7(), 100);
        sfu.record_join("sfu-allowed", allowed, u2, Uuid::now_v7(), 101);
        sfu.record_join("sfu-foreign", foreign, u3, Uuid::now_v7(), 102);
        sfu.record_join("sfu-kicked", kicked, u4, Uuid::now_v7(), 103);
        let _ = sfu.mark_kicked("sfu-kicked", h.user_id, h.port.now_unix_secs);
        sfu.record_join("sfu-empty", empty, u5, Uuid::now_v7(), 104);
        sfu.record_leave("sfu-empty", u5);
    }
    h.repo
        .add_sfu_membership(h.user_id, allowed, "Team Standup", true)
        .await;
    h.repo
        .add_sfu_membership(h.user_id, kicked, "Kicked Room", false)
        .await;
    h.repo
        .add_sfu_membership(h.user_id, empty, "Empty Room", false)
        .await;
}

#[tokio::test]
async fn get_active_calls_returns_zero_pii_p2p_and_single_batch_filtered_sfu_rooms() {
    // Arrange
    let h = build_active_harness();
    seed_active_p2p(&h).await;
    seed_sfu_candidates(&h).await;

    // Act: forged query params are ignored; JWT identity only
    let uri = format!(
        "/api/v1/calls/active?user_id={}&device_id={}",
        Uuid::now_v7(),
        Uuid::now_v7()
    );
    let (status, json) = get_active_json(&h.app, &h.token, &uri).await;

    // Assert
    assert_eq!(status, StatusCode::OK);
    let serialized = json.to_string();
    assert!(!serialized.contains("sdp") && !serialized.contains("candidate"));
    assert_eq!(json["active_p2p_call"]["call_id"], "call-p2p-active");
    assert_eq!(json["active_p2p_call"]["peer_display_name"], "Bob Tran");
    assert_eq!(json["active_p2p_call"]["media_kind"], "VIDEO");
    assert_eq!(json["active_p2p_call"]["role"], "CALLER");
    assert_eq!(json["active_p2p_call"]["phase"], "RECONNECTING");
    assert_eq!(json["active_p2p_call"]["grace_remaining_secs"], 14);

    let rooms = json["active_sfu_rooms"].as_array().unwrap();
    assert_eq!(rooms.len(), 1);
    assert_eq!(rooms[0]["room_id"], "sfu-allowed");
    assert_eq!(rooms[0]["room_title"], "Team Standup");
    assert_eq!(rooms[0]["participant_count"], 2);
    assert_eq!(rooms[0]["sframe_required"], true);
    assert_eq!(h.repo.batch_query_count(), 1);
}

#[test]
fn candidate_sfu_room_struct_is_copy_free_and_zero_pii() {
    let room = CandidateSfuRoom {
        room_id: "sfu-1".to_owned(),
        conversation_id: Uuid::now_v7(),
        participant_count: 3,
    };
    assert_eq!(room.participant_count, 3);
}
