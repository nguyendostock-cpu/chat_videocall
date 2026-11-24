//! Live PG18 integration tests for Phase 4 QUIC (`quinn` UDP + ALPN `"chat-v1-quic"` +
//! `ClientHello.capabilities`), Geo-Region failover + TURN IP-binding (`SEC-G2-L01`),
//! `sframe_required`, and SFU `CLOSE_PRODUCER` with anti-BOLA `403` (`US-044`, `US-045`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod common;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use chat_proto::v1::{self as proto, wire_payload::Body};
use chrono::Utc;
use reqwest::{Client, Method};
use rustls::pki_types::CertificateDer;
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

use chat_common::security::Redacted;
use chat_common::turn_binding::{TurnIpBindingScope, verify_turn_username_ip_binding};
use chat_gateway::admin_socket::dispatch_admin_command;
use chat_gateway::app::{RunningGateway, run_migrations};
use chat_gateway::quic::{read_framed_envelope, write_framed_envelope};
use chat_gateway::state::{AppState, GatewayConfig};
use chat_gateway::ws::codec::{
    CURRENT_PROTOCOL_VERSION, decode_envelope_async, encode_envelope_async,
};
use chat_gateway::ws::session::{
    CAPABILITY_E2EE_V1, CAPABILITY_QUIC_WEBTRANSPORT, CAPABILITY_SMART_HEARTBEAT,
};
use chat_sfu_node::region::{RegionEndpoint, RegionHealthStatus};

use common::sfu_live_fixtures::{bind_udp_transport, ctrl, join_with_header_token, sfu_body};
use common::ws_client::WsConn;
use common::{TestGateway, database_url_from_env, require_live_services};

struct LiveGw {
    running: RunningGateway,
    http: Client,
    base_url: String,
    _dir: TempDir,
}

async fn spawn_gw(db_url: &str) -> LiveGw {
    let pool = PgPoolOptions::new()
        .max_connections(12)
        .connect(db_url)
        .await
        .unwrap();
    run_migrations(&pool).await.unwrap();
    let dir = TempDir::new().unwrap();
    let hl = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ml = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = hl.local_addr().unwrap();

    let mut cfg = GatewayConfig::for_testing(db_url, dir.path().to_path_buf());
    cfg.public_base_url = format!("http://{addr}");
    cfg.sfu.enabled = true;
    cfg.sfu.signaling_endpoint = format!("ws://{addr}/v1/ws");
    (cfg.sfu.udp_port_min, cfg.sfu.udp_port_max) = (0, 0);
    cfg.turn.shared_secret = Some(Redacted::new("phase4-live-turn-secret".to_owned()));
    cfg.region_media.multi_region_enabled = true;
    "ap-southeast".clone_into(&mut cfg.region_media.local_region);
    cfg.region_media.turn_ip_binding_enabled = true;
    cfg.region_media.turn_ip_binding_salt = Some(Redacted::new("phase4-ip-salt".to_owned()));
    cfg.quic.enabled = true;
    "127.0.0.1:0".clone_into(&mut cfg.quic.listen_addr);

    let st = AppState::build(pool, &cfg).await.unwrap();
    let _ = st.ttl_gc.run_cycle().await;
    seed_two_regions(&st);
    let running = RunningGateway::start(st, &cfg, hl, ml, false, false)
        .await
        .unwrap();
    let http = Client::builder().no_proxy().build().unwrap();
    LiveGw {
        running,
        http,
        base_url: cfg.public_base_url,
        _dir: dir,
    }
}

fn mk_region(
    code: &str,
    name: &str,
    host: &str,
    cpu: u8,
    st: RegionHealthStatus,
) -> RegionEndpoint {
    RegionEndpoint {
        region_code: code.into(),
        display_name: name.into(),
        sfu_signaling_endpoint: format!("wss://sfu-{host}.example.test/v1/ws"),
        turn_urls: vec![
            format!("stun:turn-{host}.example.test:3478"),
            format!("turn:turn-{host}.example.test:3478?transport=udp"),
        ],
        priority_weight: if cpu > 70 { 10 } else { 20 },
        rtt_ms: if cpu > 70 { 15 } else { 45 },
        health_status: st,
        cpu_core_pct: cpu,
        active_rooms: 2,
        last_heartbeat_unix_secs: Utc::now().timestamp(),
        consecutive_failures: 0,
    }
}

fn seed_two_regions(st: &AppState) {
    for (c, n, h, cpu, s) in [
        (
            "ap-southeast",
            "Singapore",
            "ap",
            88,
            RegionHealthStatus::Degraded,
        ),
        (
            "eu-central",
            "Frankfurt",
            "eu",
            22,
            RegionHealthStatus::Healthy,
        ),
    ] {
        st.region_directory
            .upsert_region(mk_region(c, n, h, cpu, s))
            .unwrap();
    }
}

async fn api_json(gw: &LiveGw, m: Method, p: &str, tok: &str, body: Option<Value>) -> Value {
    let mut r = gw
        .http
        .request(m, format!("{}{p}", gw.base_url))
        .header("authorization", TestGateway::bearer(tok));
    if let Some(v) = body {
        r = r.json(&v);
    }
    r.send().await.unwrap().json().await.unwrap()
}

async fn get(gw: &LiveGw, p: &str, tok: &str) -> Value {
    api_json(gw, Method::GET, p, tok, None).await
}

async fn post(gw: &LiveGw, p: &str, tok: &str, body: Value) -> Value {
    api_json(gw, Method::POST, p, tok, Some(body)).await
}

async fn reg(gw: &LiveGw, prefix: &str) -> (Uuid, Uuid, String) {
    let suffix = &Uuid::now_v7().simple().to_string()[20..];
    let uname = format!("{prefix}_{suffix}");
    let body = json!({"username":uname,"email":format!("{uname}@quic.test"),"password":format!("Str0ng!P_{suffix}"),
        "display_name":prefix,"device_name":"QUIC","platform":"LINUX","app_version":"0.4.0","invite_code":null});
    let val = post(gw, "/api/v1/auth/register", "", body).await;
    let uid = Uuid::parse_str(val["user"]["id"].as_str().unwrap()).unwrap();
    let did = Uuid::parse_str(val["device_id"].as_str().unwrap()).unwrap();
    (uid, did, val["access_token"].as_str().unwrap().to_owned())
}

fn build_quic_client(cert_der: &[u8]) -> quinn::Endpoint {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(cert_der.to_vec())).unwrap();
    let prov = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(prov)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"chat-v1-quic".to_vec()];
    let qcfg = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
    let mut ep =
        quinn::Endpoint::client(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).unwrap();
    ep.set_default_client_config(quinn::ClientConfig::new(Arc::new(qcfg)));
    ep
}

async fn verify_regions_and_turn(gw: &LiveGw, tok: &str) {
    let reg_v = get(gw, "/api/v1/calls/regions", tok).await;
    assert_eq!(reg_v["default_region"], "ap-southeast");
    assert!(reg_v["regions"].as_array().unwrap().len() >= 2);

    let ice = get(gw, "/api/v1/calls/ice-servers?region=ap-southeast", tok).await;
    assert_eq!(
        (
            ice["selected_region"].as_str(),
            ice["failover_applied"].as_bool(),
            ice["turn_client_ip_bound"].as_bool()
        ),
        (Some("eu-central"), Some(true), Some(true))
    );
    let salt = Redacted::new("phase4-ip-salt".to_owned());
    let u = ice["ice_servers"][1]["username"].as_str().unwrap();
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let scope = TurnIpBindingScope::ExactIp;
    assert!(
        verify_turn_username_ip_binding(u, ip, Utc::now().timestamp(), Some(&salt), scope).unwrap()
    );
}

async fn create_e2ee_sfu_room(
    gw: &LiveGw,
    alice: &(Uuid, Uuid, String),
    bob: &(Uuid, Uuid, String),
) -> (String, String, String) {
    let cb = json!({"conv_type": "GROUP", "title": "P4 SFU", "member_user_ids": [bob.0]});
    let cv = post(gw, "/api/v1/conversations", &alice.2, cb).await;
    let cid = Uuid::parse_str(cv["id"].as_str().unwrap()).unwrap();
    let sql = "INSERT INTO conversation_e2ee_state (conversation_id,e2ee_enabled,sframe_enabled,current_sframe_epoch) \
               VALUES ($1,TRUE,TRUE,1) ON CONFLICT (conversation_id) DO UPDATE SET sframe_enabled=TRUE";
    sqlx::query(sql)
        .bind(cid)
        .execute(&gw.running.state.pool)
        .await
        .unwrap();

    let ar = json!({"conversation_id": cid, "can_publish": true, "can_screen_share": true});
    let p_a = "/api/v1/calls/call-p4/sfu-token?region=ap-southeast";
    let asfu = post(gw, p_a, &alice.2, ar).await;
    assert_eq!(
        (
            asfu["region"].as_str(),
            asfu["failover_applied"].as_bool(),
            asfu["sframe_required"].as_bool()
        ),
        (Some("eu-central"), Some(true), Some(true))
    );
    let room = asfu["room_id"].as_str().unwrap().to_owned();
    let a_tok = asfu["call_join_token"].as_str().unwrap().to_owned();

    let br = json!({"conversation_id": cid, "room_id": room, "can_publish": true});
    let bsfu = post(gw, "/api/v1/calls/call-p4/sfu-token", &bob.2, br).await;
    (
        room,
        a_tok,
        bsfu["call_join_token"].as_str().unwrap().to_owned(),
    )
}

async fn verify_quic_handshake(gw: &LiveGw, dev: Uuid, tok: &str) {
    let addr = gw.running.quic_addr.expect("QUIC listener bound");
    let ep = build_quic_client(gw.running.quic_cert_der.as_ref().unwrap());
    let conn = ep.connect(addr, "localhost").unwrap().await.unwrap();
    let (mut qs, mut qr) = conn.open_bi().await.unwrap();
    let hello = proto::WirePayload {
        body: Some(Body::ClientHello(proto::ClientHello {
            protocol_version: CURRENT_PROTOCOL_VERSION,
            access_token: tok.to_owned(),
            device_id: dev.to_string(),
            platform: proto::Platform::Linux as i32,
            app_version: "0.4.0".to_owned(),
            supports_zstd: false,
            capabilities: vec![
                CAPABILITY_E2EE_V1.into(),
                CAPABILITY_QUIC_WEBTRANSPORT.into(),
                CAPABILITY_SMART_HEARTBEAT.into(),
            ],
        })),
    };
    let wire = encode_envelope_async(1, Utc::now().timestamp_millis(), hello, false)
        .await
        .unwrap();
    write_framed_envelope(&mut qs, &wire).await.unwrap();
    let raw_sh = read_framed_envelope(&mut qr).await.unwrap().unwrap();
    assert!(matches!(
        decode_envelope_async(raw_sh).await.unwrap().payload.body,
        Some(Body::ServerHello(_))
    ));

    let adm = &gw.running.state.admin_socket;
    let (_, _, raw) = dispatch_admin_command("GET", "/admin/v1/cluster/status", adm).await;
    let cj: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(cj["quic_enabled"], true);
    assert_eq!(cj["quic_active_connections"], 1);
    conn.close(0u32.into(), b"done");
}

async fn connect_and_produce(
    gw: &LiveGw,
    alice: &(Uuid, Uuid, String),
    bob: &(Uuid, Uuid, String),
    room: &str,
    tokens: (&str, &str),
) -> (WsConn, WsConn, String, tokio::net::UdpSocket) {
    let deps = Arc::clone(&gw.running.state.ws_deps);
    let mut ws_a = WsConn::connect(deps.clone(), &alice.2, alice.1, proto::Platform::Linux).await;
    let mut ws_b = WsConn::connect(deps, &bob.2, bob.1, proto::Platform::Linux).await;
    let _ = join_with_header_token(&mut ws_a, 20, room, tokens.0, json!({})).await;
    let _ = join_with_header_token(&mut ws_b, 21, room, tokens.1, json!({})).await;
    let (tid, _, sock) = bind_udp_transport(&mut ws_a, 22, room, "send").await;
    let pp = json!({"transport_id": tid, "kind": "video", "source_kind": "screen_share", "ssrc": 0x5566_7788_u32});
    let prod = ctrl(&mut ws_a, 24, room, "PRODUCE", pp).await;
    let pid = prod["producer_id"].as_str().unwrap().to_owned();
    (ws_a, ws_b, pid, sock)
}

async fn verify_close_producer(
    gw: &LiveGw,
    alice: &(Uuid, Uuid, String),
    bob: &(Uuid, Uuid, String),
    room: &str,
    tokens: (&str, &str),
) {
    let (mut ws_a, mut ws_b, pid, _sock) = connect_and_produce(gw, alice, bob, room, tokens).await;
    let cp = json!({"producer_id": pid});
    ws_b.send(25, sfu_body(room, "CLOSE_PRODUCER", &cp)).await;
    ws_b.wait(
        |_, b| matches!(b, Body::ErrorFrame(e) if e.code == proto::ErrorCode::Forbidden as i32),
    )
    .await;
    assert_eq!(
        ctrl(&mut ws_a, 26, room, "CLOSE_PRODUCER", cp).await["closed"],
        true
    );
    let mut payload = Value::Null;
    ws_b.wait(|_, b| {
        matches!(b, Body::SfuEvent(ev) if ev.event_type == "PRODUCER_CLOSED" && {
            payload = serde_json::from_slice(&ev.json_payload).unwrap();
            true
        })
    })
    .await;
    let ok = (
        payload["producer_id"].as_str(),
        payload["kind"].as_str(),
        payload["source_kind"].as_str(),
    );
    assert_eq!(
        ok,
        (Some(pid.as_str()), Some("video"), Some("screen_share"))
    );
    ws_a.close().await;
    ws_b.close().await;
}

#[tokio::test]
async fn quic_listener_geo_region_failover_turn_ip_binding_and_close_producer_live_pg18() {
    let Some(db_url) = database_url_from_env() else {
        assert!(
            !require_live_services(),
            "TEST_REQUIRE_LIVE_DB=1 requires DATABASE_URL"
        );
        return;
    };
    let gw = spawn_gw(&db_url).await;
    let (alice, bob) = (reg(&gw, "qr_a").await, reg(&gw, "qr_b").await);
    verify_regions_and_turn(&gw, &alice.2).await;
    let (room, a_join, b_join) = create_e2ee_sfu_room(&gw, &alice, &bob).await;
    verify_quic_handshake(&gw, alice.1, &alice.2).await;
    verify_close_producer(&gw, &alice, &bob, &room, (&a_join, &b_join)).await;
    let _ = gw.running.shutdown("TEST_DONE").await;
}
