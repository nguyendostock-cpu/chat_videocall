use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, TimeZone, Utc};
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::error::AppError;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
use chat_sync_engine::broker::{
    BrokerEvent, BrokerSubscription, BrokerTopic, InProcessBroker, MessageBroker as _,
};

use super::{DeviceRow, DevicesRepository, DevicesState, router};
use crate::audit::{AuditLogger, InMemoryAuditSink};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::middleware::real_ip::TrustedProxies;
use crate::ws::session::MokaSessionRevocationCache;

#[derive(Debug, Default)]
struct InMemoryDevicesRepo {
    devices: Mutex<HashMap<Uuid, (Uuid, u32, bool, DeviceRow)>>,
}

#[async_trait]
impl DevicesRepository for InMemoryDevicesRepo {
    async fn list_active_devices(&self, user_id: Uuid) -> Result<Vec<DeviceRow>, AppError> {
        let guard = self.devices.lock().unwrap();
        Ok(guard
            .values()
            .filter(|(uid, _, revoked, _)| *uid == user_id && !revoked)
            .map(|(_, _, _, row)| row.clone())
            .collect())
    }

    async fn update_push_tokens(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        _push_token: Option<&str>,
        _voip_push_token: Option<&str>,
    ) -> Result<bool, AppError> {
        let guard = self.devices.lock().unwrap();
        Ok(guard
            .get(&device_id)
            .is_some_and(|(uid, _, revoked, _)| *uid == user_id && !revoked))
    }

    async fn revoke_device(
        &self,
        user_id: Uuid,
        target_device_id: Uuid,
        _reason: &str,
    ) -> Result<Option<u32>, AppError> {
        let mut guard = self.devices.lock().unwrap();
        let Some((uid, sver, revoked, _)) = guard.get_mut(&target_device_id) else {
            return Ok(None);
        };
        if *uid != user_id || *revoked {
            return Ok(None);
        }
        let old = *sver;
        *revoked = true;
        *sver += 1;
        Ok(Some(old))
    }
}

#[derive(Clone)]
struct TestAppState {
    devices: DevicesState,
    jwt: AuthJwtState,
    trusted: TrustedProxies,
}

impl FromRef<TestAppState> for DevicesState {
    fn from_ref(input: &TestAppState) -> Self {
        input.devices.clone()
    }
}

impl FromRef<TestAppState> for AuthJwtState {
    fn from_ref(input: &TestAppState) -> Self {
        input.jwt.clone()
    }
}

impl FromRef<TestAppState> for TrustedProxies {
    fn from_ref(input: &TestAppState) -> Self {
        input.trusted.clone()
    }
}

struct DevicesHarness {
    app: Router,
    jwt: AuthJwtState,
    audit_sink: Arc<InMemoryAuditSink>,
    sub: BrokerSubscription,
    token: String,
    current_dev: Uuid,
    target_dev: Uuid,
}

fn make_device_row(id: Uuid, name: &str, platform: &str, now: DateTime<Utc>) -> DeviceRow {
    DeviceRow {
        id,
        device_name: name.to_owned(),
        platform: platform.to_owned(),
        app_version: "0.1.0".to_owned(),
        last_seen_at: now,
    }
}

fn seed_test_devices(now: DateTime<Utc>) -> (Arc<InMemoryDevicesRepo>, Uuid, Uuid, Uuid) {
    let (user_id, current_dev, target_dev) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let repo = Arc::new(InMemoryDevicesRepo::default());
    let mut guard = repo.devices.lock().unwrap();
    guard.insert(
        current_dev,
        (
            user_id,
            1,
            false,
            make_device_row(current_dev, "Laptop", "LINUX", now),
        ),
    );
    guard.insert(
        target_dev,
        (
            user_id,
            2,
            false,
            make_device_row(target_dev, "Phone", "ANDROID", now),
        ),
    );
    drop(guard);
    (repo, user_id, current_dev, target_dev)
}

async fn build_devices_harness() -> DevicesHarness {
    let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    let clock: Arc<dyn chat_common::clock::Clock> = Arc::new(FixedClock::new(start));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [15_u8; 32],
        "chat-server",
        "chat-client",
    ));
    let jwt = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock),
    );
    let broker = Arc::new(InProcessBroker::default());
    let sub = broker
        .subscribe(BrokerTopic::SessionRevocations)
        .await
        .unwrap();
    let audit_sink = Arc::new(InMemoryAuditSink::default());
    let audit = Arc::new(AuditLogger::new(
        Arc::clone(&audit_sink) as Arc<_>,
        Arc::clone(&clock),
        [1_u8; 32],
    ));
    let (repo, user_id, current_dev, target_dev) = seed_test_devices(start);

    let app = router().with_state(TestAppState {
        devices: DevicesState {
            repo,
            jwt: jwt.clone(),
            rate_limiter: Arc::new(RateLimitState::new()),
            broker,
            audit,
        },
        jwt: jwt.clone(),
        trusted: TrustedProxies::loopback_only(),
    });
    let token = jwt
        .jwt_codec
        .issue_access_token(
            user_id,
            current_dev,
            1,
            clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap()
        .expose()
        .clone();
    DevicesHarness {
        app,
        jwt,
        audit_sink,
        sub,
        token,
        current_dev,
        target_dev,
    }
}

#[tokio::test]
async fn delete_device_marks_moka_revoked_publishes_force_logout_and_writes_audit() {
    // Arrange
    let mut h = build_devices_harness().await;

    // Act
    let req = Request::builder()
        .method(Method::DELETE)
        .uri(format!("/api/v1/devices/{}", h.target_dev))
        .header(header::AUTHORIZATION, format!("Bearer {}", h.token))
        .body(Body::empty())
        .unwrap();
    let res = h.app.oneshot(req).await.unwrap();
    let broker_msg = h.sub.recv().await.unwrap();

    // Assert
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(h.jwt.is_revoked(h.target_dev, 2));
    assert!(!h.jwt.is_revoked(h.current_dev, 1));
    assert!(matches!(
        broker_msg.event,
        BrokerEvent::SessionRevoked(sig)
            if sig.device_id == h.target_dev && sig.revoked_session_ver == 2
    ));
    assert_eq!(h.audit_sink.snapshot().len(), 1);
}
