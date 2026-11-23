//! Shared ICE/TURN and SFU test harnesses for `modules::calls` unit tests.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;
use axum::Router;
use axum::extract::FromRef;
use chrono::{TimeZone, Utc};
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::{SfuConfig, TurnServerConfig};
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec, Redacted};
use chat_sfu_node::{
    SfuControlEnvelope, SfuControlOutcome, SfuEmittedEvent, SfuError, SfuHealthStatus,
    SfuMediaBackend, SfuRoomSpec, SfuRoomSummary,
};

use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::session::MokaSessionRevocationCache;

use super::super::{
    CallJoinTokenSigner, CallMembershipChecker, CallsState, DEFAULT_SFU_TOKEN_AUDIENCE,
    DEFAULT_SFU_TOKEN_ISSUER, InMemoryCallMembershipChecker, router,
};

#[derive(Clone)]
pub(super) struct TestState {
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

pub(super) fn build_harness(secret: Option<&str>) -> (Router, String, Uuid, i64) {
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

#[derive(Debug, Default)]
pub(super) struct MockSfuBackend {
    rooms: StdMutex<HashMap<String, SfuRoomSummary>>,
    revoked: StdMutex<HashSet<(Uuid, Uuid)>>,
}

impl MockSfuBackend {
    pub(super) fn set_room(&self, room_id: &str, conversation_id: Uuid, participant_count: usize) {
        self.rooms.lock().unwrap().insert(
            room_id.to_owned(),
            SfuRoomSummary {
                room_id: room_id.to_owned(),
                conversation_id,
                participant_count,
                active_producers: 0,
                worker_id: 0,
                created_at_unix_secs: 1_760_000_000,
            },
        );
    }

    pub(super) fn revoke_member(&self, conversation_id: Uuid, user_id: Uuid) {
        self.revoked
            .lock()
            .unwrap()
            .insert((conversation_id, user_id));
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
            conversation_id: spec.conversation_id,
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

    fn is_member_revoked(&self, conversation_id: Uuid, user_id: Uuid, _now_unix_secs: i64) -> bool {
        self.revoked
            .lock()
            .unwrap()
            .contains(&(conversation_id, user_id))
    }
}

pub(super) struct SfuTestHarness {
    pub(super) app: Router,
    pub(super) token: String,
    pub(super) user_id: Uuid,
    pub(super) device_id: Uuid,
    pub(super) now_unix: i64,
    pub(super) membership: Arc<InMemoryCallMembershipChecker>,
    pub(super) backend: Arc<MockSfuBackend>,
    pub(super) signer: Arc<CallJoinTokenSigner>,
}

pub(super) fn build_sfu_harness() -> SfuTestHarness {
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
        Arc::clone(&membership) as Arc<dyn CallMembershipChecker>,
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
