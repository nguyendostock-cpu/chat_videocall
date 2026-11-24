use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use serde_json::Value;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::error::AppError;
use chat_common::security::Ed25519JwtCodec;
use chat_sync_engine::broker::{
    BrokerEvent, BrokerSubscription, BrokerTopic, InProcessBroker, MessageBroker,
};

use super::{
    AdminRepository, AdminRevokedDevice, AdminSocketState, ConfigReloadProvider,
    EnvConfigReloadProvider, handle_admin_stream,
};
use crate::audit::{AuditLogger, InMemoryAuditSink};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::hub::WsHub;
use crate::ws::session::MokaSessionRevocationCache;

#[derive(Debug, Default)]
struct MockAdminRepo {
    active_devices: Mutex<HashMap<Uuid, (Uuid, u32)>>,
    reset_tokens: Mutex<Vec<(Uuid, Vec<u8>)>>,
}

#[async_trait]
impl AdminRepository for MockAdminRepo {
    async fn kick_user(
        &self,
        user_id: Uuid,
        _now: DateTime<Utc>,
    ) -> Result<Vec<AdminRevokedDevice>, AppError> {
        let mut guard = self.active_devices.lock().unwrap();
        let keys: Vec<Uuid> = guard
            .iter()
            .filter(|(_, (uid, _))| *uid == user_id)
            .map(|(did, _)| *did)
            .collect();
        let mut out = Vec::new();
        for did in keys {
            if let Some((uid, sver)) = guard.remove(&did) {
                out.push(AdminRevokedDevice {
                    user_id: uid,
                    device_id: did,
                    session_ver: sver,
                });
            }
        }
        Ok(out)
    }

    async fn revoke_device(
        &self,
        device_id: Uuid,
        _now: DateTime<Utc>,
    ) -> Result<Option<AdminRevokedDevice>, AppError> {
        let mut guard = self.active_devices.lock().unwrap();
        Ok(guard
            .remove(&device_id)
            .map(|(user_id, session_ver)| AdminRevokedDevice {
                user_id,
                device_id,
                session_ver,
            }))
    }

    async fn issue_reset_password_token(
        &self,
        user_id: Uuid,
        token_hash: &[u8],
        _expires_at: DateTime<Utc>,
    ) -> Result<bool, AppError> {
        self.reset_tokens
            .lock()
            .unwrap()
            .push((user_id, token_hash.to_vec()));
        Ok(true)
    }
}

#[derive(Debug)]
struct StaticReloadProvider(RuntimeConfig);

impl ConfigReloadProvider for StaticReloadProvider {
    fn load_updated_config(&self, _current: &RuntimeConfig) -> Result<RuntimeConfig, AppError> {
        Ok(self.0.clone())
    }
}

struct AdminHarness {
    state: Arc<AdminSocketState>,
    repo: Arc<MockAdminRepo>,
    jwt: AuthJwtState,
    config_store: Arc<RuntimeConfigStore>,
    audit_sink: Arc<InMemoryAuditSink>,
    sub: BrokerSubscription,
    user_id: Uuid,
    dev_1: Uuid,
    dev_2: Uuid,
}

fn seed_admin_repo() -> (Arc<MockAdminRepo>, Uuid, Uuid, Uuid) {
    let (user_id, dev_1, dev_2) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let repo = Arc::new(MockAdminRepo::default());
    {
        let mut guard = repo.active_devices.lock().unwrap();
        guard.insert(dev_1, (user_id, 1));
        guard.insert(dev_2, (user_id, 2));
    }
    (repo, user_id, dev_1, dev_2)
}

fn build_test_audit(
    clock: &Arc<dyn chat_common::clock::Clock>,
) -> (Arc<InMemoryAuditSink>, Arc<AuditLogger>) {
    let audit_sink = Arc::new(InMemoryAuditSink::default());
    let audit = Arc::new(AuditLogger::new(
        Arc::clone(&audit_sink) as Arc<_>,
        Arc::clone(clock),
        [7_u8; 32],
    ));
    (audit_sink, audit)
}

async fn build_admin_harness() -> AdminHarness {
    let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    let clock: Arc<dyn chat_common::clock::Clock> = Arc::new(FixedClock::new(start));
    let config_store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
    let ws_hub = Arc::new(WsHub::new(
        Some(Arc::clone(&config_store)),
        Arc::clone(&clock),
    ));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [44_u8; 32],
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
    let (audit_sink, audit) = build_test_audit(&clock);
    let (repo, user_id, dev_1, dev_2) = seed_admin_repo();
    let reload_provider = Arc::new(StaticReloadProvider(RuntimeConfig {
        server_ttl_days: 21,
        allow_public_signup: true,
        ..RuntimeConfig::default()
    }));
    let state = Arc::new(AdminSocketState {
        repo: Arc::clone(&repo) as Arc<dyn AdminRepository>,
        ws_hub,
        jwt: jwt.clone(),
        config_store: Arc::clone(&config_store),
        rate_limiter: Arc::new(RateLimitState::new()),
        broker: Arc::clone(&broker) as Arc<dyn MessageBroker>,
        audit,
        reload_provider,
        clock,
        started_at_secs: start.timestamp() - 10,
        sfu_enabled: false,
        sfu_backend: None,
        cluster_runtime: None,
    });
    AdminHarness {
        state,
        repo,
        jwt,
        config_store,
        audit_sink,
        sub,
        user_id,
        dev_1,
        dev_2,
    }
}

async fn send_raw_admin_http(state: Arc<AdminSocketState>, raw_req: &str) -> (u16, Value) {
    let (mut client, server) = tokio::io::duplex(16 * 1024);
    let task = tokio::spawn(async move {
        handle_admin_stream(server, state).await;
    });

    client.write_all(raw_req.as_bytes()).await.unwrap();
    client.shutdown().await.unwrap();

    let mut resp_bytes = Vec::new();
    client.read_to_end(&mut resp_bytes).await.unwrap();
    task.await.unwrap();

    let resp_str = String::from_utf8(resp_bytes).unwrap();
    let (head, body) = resp_str.split_once("\r\n\r\n").unwrap();
    let status_code: u16 = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (status_code, serde_json::from_str(body).unwrap())
}

#[tokio::test]
async fn admin_socket_executes_all_5_commands_cross_platform() {
    // Arrange
    let mut h = build_admin_harness().await;

    // Act 1: stats
    let (st_code, st_json) = send_raw_admin_http(
        Arc::clone(&h.state),
        "GET /admin/v1/stats HTTP/1.1\r\nHost: localhost\r\n\r\n",
    )
    .await;
    assert_eq!(st_code, 200);
    assert_eq!(st_json["server_ttl_days"], 14);

    // Act 2: revoke single device
    let (revoke_status, revoke_body) = send_raw_admin_http(
        Arc::clone(&h.state),
        &format!(
            "POST /admin/v1/devices/{}/revoke HTTP/1.1\r\nHost: localhost\r\n\r\n",
            h.dev_1
        ),
    )
    .await;
    assert_eq!(revoke_status, 200);
    assert_eq!(revoke_body["revoked"], true);
    assert!(h.jwt.is_revoked(h.dev_1, 1));
    assert!(matches!(
        h.sub.recv().await.unwrap().event,
        BrokerEvent::SessionRevoked(sig) if sig.device_id == h.dev_1
    ));

    // Act 3: kick remaining user devices
    let (kick_code, kick_json) = send_raw_admin_http(
        Arc::clone(&h.state),
        &format!(
            "POST /admin/v1/users/{}/kick HTTP/1.1\r\nHost: localhost\r\n\r\n",
            h.user_id
        ),
    )
    .await;
    assert_eq!(kick_code, 200);
    assert_eq!(kick_json["revoked_devices"], 1);
    assert!(h.jwt.is_revoked(h.dev_2, 2));

    // Act 4: reset-password-token
    let (rst_code, rst_json) = send_raw_admin_http(
        Arc::clone(&h.state),
        &format!(
            "POST /admin/v1/users/{}/reset-password-token HTTP/1.1\r\nHost: localhost\r\n\r\n",
            h.user_id
        ),
    )
    .await;
    assert_eq!(rst_code, 200);
    assert!(!rst_json["reset_token"].as_str().unwrap().is_empty());
    assert_eq!(h.repo.reset_tokens.lock().unwrap().len(), 1);

    // Act 5: config/reload
    let (reload_status, reload_body) = send_raw_admin_http(
        Arc::clone(&h.state),
        "POST /admin/v1/config/reload HTTP/1.1\r\nHost: localhost\r\n\r\n",
    )
    .await;
    assert_eq!(reload_status, 200);
    assert_eq!(reload_body["server_ttl_days"], 21);
    assert!(h.config_store.load().allow_public_signup);
    assert_eq!(h.audit_sink.snapshot().len(), 4);
}

#[test]
fn env_config_reload_provider_parses_env_file_comments_exports_and_quotes() {
    // Arrange
    let dir = tempfile::tempdir().unwrap();
    let env_file = dir.path().join("chat-gateway.env");
    std::fs::write(
        &env_file,
        "\
# Systemd EnvironmentFile comment
   
SERVER_TTL_DAYS=21
export ALLOW_PUBLIC_SIGNUP=\"true\"
SERVER_DRAINING='yes'
ARGON2_MAX_CONCURRENCY=4
",
    )
    .unwrap();
    let provider = EnvConfigReloadProvider::with_env_file(&env_file);
    let initial = RuntimeConfig::default();

    // Act
    let reloaded = provider.load_updated_config(&initial).expect("reload ok");

    // Assert
    assert_eq!(reloaded.server_ttl_days, 21);
    assert!(reloaded.allow_public_signup);
    assert!(reloaded.is_draining);
    assert_eq!(reloaded.argon2_max_concurrency, 4);

    // Negative case: invalid TTL outside 7..=30 is rejected
    std::fs::write(&env_file, "SERVER_TTL_DAYS=99\n").unwrap();
    assert!(provider.load_updated_config(&initial).is_err());
}

#[tokio::test]
async fn admin_stats_reports_sfu_rooms_participants_and_workers_when_enabled() {
    use chat_sfu_node::{SfuMediaBackend as _, SfuRoomSpec};
    // Arrange
    let h = build_admin_harness().await;
    let sfu_cfg = chat_common::config::SfuConfig {
        enabled: true,
        worker_count: 2,
        udp_port_min: 0,
        udp_port_max: 0,
        ..chat_common::config::SfuConfig::default()
    };
    let verifier = crate::modules::calls::CallJoinTokenSigner::from_seed([9_u8; 32], "iss", "aud")
        .to_verifier()
        .unwrap();
    let clock = Arc::new(chat_common::clock::SystemClock) as Arc<dyn chat_common::clock::Clock>;
    let backend = Arc::new(
        chat_sfu_node::SfuRouterBackend::from_sfu_config(&sfu_cfg, verifier, clock).unwrap(),
    );
    backend
        .allocate_room(SfuRoomSpec {
            room_id: "admin-room-1".to_owned(),
            conversation_id: Uuid::now_v7(),
            max_participants: 8,
            created_at_unix_secs: 1_760_000_000,
        })
        .await
        .unwrap();
    let sfu_state = (*h.state).clone().with_sfu(true, Some(backend));

    // Act
    let (status, _, body) =
        super::dispatch_admin_command("GET", "/admin/v1/stats", &sfu_state).await;

    // Assert
    assert_eq!(status, 200);
    let parsed_stats: super::types::AdminStatsResponse = serde_json::from_str(&body).unwrap();
    assert!(parsed_stats.sfu_enabled);
    assert_eq!(parsed_stats.sfu_active_rooms, 1);
    assert_eq!(parsed_stats.sfu_active_participants, 0);
    assert_eq!(parsed_stats.sfu_active_workers, 2);
}
