//! Live PG18 + mock APNs/FCM push environment fixtures for call signaling integration tests.

use std::sync::Arc;
use std::time::Duration;

use axum::{
    Json, Router,
    extract::State,
    http::{StatusCode, Uri},
    routing::post,
};
use chrono::Utc;
use reqwest::{Client, Method};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use tempfile::TempDir;
use tokio::{net::TcpListener, sync::Mutex};
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_gateway::app::{RunningGateway, run_migrations};
use chat_gateway::state::{AppState, GatewayConfig};
use chat_proto::v1::{self as proto, wire_payload::Body};

use super::ws_client::WsConn;
use super::{database_url_from_env, require_live_services};

pub(crate) type PushLog = Arc<Mutex<Vec<(String, Value)>>>;
pub(crate) type User = (Uuid, Uuid, String);

pub(crate) struct PushSignalingEnv {
    pub(crate) running: RunningGateway,
    pub(crate) http: Client,
    pub(crate) clock: Arc<FixedClock>,
    pub(crate) pushes: PushLog,
    pub(crate) mock_task: tokio::task::JoinHandle<()>,
    _dir: TempDir,
}

impl PushSignalingEnv {
    pub(crate) async fn api(&self, m: Method, p: &str, tok: Option<&str>, body: Value) -> Value {
        let url = format!("http://{}{p}", self.running.http_addr);
        let mut req = self.http.request(m, url).json(&body);
        if let Some(t) = tok {
            req = req.header("authorization", format!("Bearer {t}"));
        }
        let resp = req.send().await.unwrap();
        assert!(resp.status().is_success(), "{p} -> {}", resp.status());
        if resp.status() == StatusCode::NO_CONTENT {
            Value::Null
        } else {
            resp.json().await.unwrap()
        }
    }

    pub(crate) async fn connect_ws(&self, u: &User, plat: proto::Platform) -> WsConn {
        WsConn::connect(Arc::clone(&self.running.state.ws_deps), &u.2, u.1, plat).await
    }

    pub(crate) async fn teardown(self) {
        self.mock_task.abort();
        // Best-effort graceful teardown after integration test assertions complete.
        let _shutdown_outcome = self.running.shutdown("TEST_TEARDOWN").await;
    }
}

pub(crate) fn id_of(v: &Value) -> Uuid {
    Uuid::parse_str(v.as_str().unwrap()).unwrap()
}

pub(crate) async fn wait_pushes(log: &PushLog, min: usize) -> Vec<(String, Value)> {
    for _ in 0..100 {
        let snap = log.lock().await.clone();
        if snap.len() >= min {
            return snap;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    log.lock().await.clone()
}

pub(crate) async fn spawn_push_signaling_env() -> Option<PushSignalingEnv> {
    let (db_url, pool) = open_pg().await?;
    let pushes: PushLog = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/3/device/{t}", post(rec_push))
        .route("/fcm/send", post(rec_push))
        .with_state(Arc::clone(&pushes));
    let mock_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let met_l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (mock_addr, http_addr) = (mock_l.local_addr().unwrap(), http_l.local_addr().unwrap());
    let mock_task = tokio::spawn(async move {
        // Mock server exits via abort() on teardown.
        let _serve_res = axum::serve(mock_l, app).await;
    });
    let dir = TempDir::new().unwrap();
    let mut cfg = GatewayConfig::for_testing(db_url, dir.path().to_path_buf());
    cfg.public_base_url = format!("http://{http_addr}");
    cfg.graceful_shutdown_timeout = Duration::from_secs(2);
    cfg.push.apns_push_endpoint = Some(format!("http://{mock_addr}"));
    cfg.push.apns_voip_topic = Some("com.chat.app.voip".into());
    cfg.push.fcm_push_endpoint = Some(format!("http://{mock_addr}/fcm/send"));
    let clock = Arc::new(FixedClock::new(Utc::now()));
    let dyn_clk = Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>;
    let state = AppState::build_with_clock(pool, &cfg, dyn_clk, true)
        .await
        .unwrap();
    // Ensure today's daily messages partition exists before CALL_EVENT inserts.
    let _gc_res = state.ttl_gc.run_cycle().await;
    let running = RunningGateway::start(state, &cfg, http_l, met_l, false, false)
        .await
        .unwrap();
    let http = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    Some(PushSignalingEnv {
        running,
        http,
        clock,
        pushes,
        mock_task,
        _dir: dir,
    })
}

pub(crate) async fn register_device_user(
    env: &PushSignalingEnv,
    pfx: &str,
    plat: &str,
) -> (User, String, String) {
    let s = &Uuid::now_v7().simple().to_string()[20..];
    let (u, pw) = (format!("{pfx}_{s}"), format!("Str0ng!Pass_{s}"));
    let body = json!({
        "username": u, "email": format!("{u}@example.test"), "password": pw, "display_name": pfx,
        "device_name": plat, "platform": plat, "app_version": "0.2.0", "invite_code": null
    });
    let r = env
        .api(Method::POST, "/api/v1/auth/register", None, body)
        .await;
    let user = (
        id_of(&r["user"]["id"]),
        id_of(&r["device_id"]),
        r["access_token"].as_str().unwrap().into(),
    );
    (user, u, pw)
}

pub(crate) fn call_invite_body(id: &str, conv: Uuid) -> Body {
    Body::CallInvite(proto::CallInvite {
        call_id: id.into(),
        conversation_id: conv.to_string(),
        media_kind: proto::CallMediaKind::Video as i32,
        sdp_offer: "v=0\r\no=- 1 1 IN IP4 127.0.0.1".into(),
        ..proto::CallInvite::default()
    })
}

pub(crate) async fn setup_users_and_dms(
    env: &PushSignalingEnv,
) -> (User, User, User, User, Uuid, Uuid) {
    let ((alice, _, _), (bob_ios, u, pw), (charlie, _, _)) = (
        register_device_user(env, "sig_a", "LINUX").await,
        register_device_user(env, "sig_b", "IOS").await,
        register_device_user(env, "sig_c", "LINUX").await,
    );
    let login = json!({"identifier": u, "password": pw, "device_name": "ANDROID", "platform": "ANDROID", "app_version": "0.2.0"});
    let r = env
        .api(Method::POST, "/api/v1/auth/login", None, login)
        .await;
    let bob_and: User = (
        bob_ios.0,
        id_of(&r["device_id"]),
        r["access_token"].as_str().unwrap().into(),
    );
    let dm_body = json!({"conv_type": "DIRECT", "member_user_ids": [bob_ios.0]});
    let dm_a = env
        .api(
            Method::POST,
            "/api/v1/conversations",
            Some(&alice.2),
            dm_body.clone(),
        )
        .await;
    let dm_c = env
        .api(
            Method::POST,
            "/api/v1/conversations",
            Some(&charlie.2),
            dm_body,
        )
        .await;
    (
        alice,
        bob_ios,
        bob_and,
        charlie,
        id_of(&dm_a["id"]),
        id_of(&dm_c["id"]),
    )
}

async fn rec_push(State(log): State<PushLog>, uri: Uri, Json(body): Json<Value>) -> StatusCode {
    let tag = if uri.path().starts_with("/fcm") {
        "fcm"
    } else {
        "apns"
    };
    log.lock().await.push((tag.into(), body));
    StatusCode::OK
}

async fn open_pg() -> Option<(String, sqlx::PgPool)> {
    let Some(url) = database_url_from_env() else {
        assert!(!require_live_services(), "DATABASE_URL required");
        return None;
    };
    let opts = PgPoolOptions::new()
        .max_connections(12)
        .acquire_timeout(Duration::from_secs(10));
    let Ok(pool) = opts.connect(&url).await else {
        assert!(!require_live_services(), "PG18 unreachable");
        return None;
    };
    run_migrations(&pool).await.unwrap();
    Some((url, pool))
}
