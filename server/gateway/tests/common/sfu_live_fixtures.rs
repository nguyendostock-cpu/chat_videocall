//! Live PG18 + SFU UDP/WS fixtures for Phase 3 SFU & Make-Before-Break integration tests (`WP-28a`).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use reqwest::{Client, Method};
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, UdpSocket};
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::security::ACCESS_TOKEN_TTL_SECS;
use chat_gateway::app::{RunningGateway, run_migrations};
use chat_gateway::state::{AppState, GatewayConfig};
use chat_proto::v1::{self as proto, wire_payload::Body as B};
use chat_sfu_node::router::RFC8285_ONE_BYTE_PROFILE;

use super::ws_client::WsConn;
use super::{database_url_from_env, require_live_services};

pub(crate) type Usr = (Uuid, Uuid, String);

pub(crate) struct SfuLiveEnv {
    pub(crate) gw: RunningGateway,
    pub(crate) http: Client,
    pub(crate) url: String,
    pub(crate) metrics: String,
    pub(crate) clk: Arc<FixedClock>,
    pub(crate) pool: PgPool,
    _dir: TempDir,
}

impl SfuLiveEnv {
    pub(crate) async fn spawn(max_rooms: usize) -> Option<Self> {
        let Some(db) = database_url_from_env() else {
            assert!(!require_live_services());
            return None;
        };
        let pool = PgPoolOptions::new()
            .max_connections(5)
            .connect(&db)
            .await
            .ok()?;
        run_migrations(&pool).await.unwrap();
        let dir = TempDir::new().unwrap();
        let hl = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ml = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg = GatewayConfig::for_testing(db, dir.path().to_path_buf());
        cfg.public_base_url = format!("http://{}", hl.local_addr().unwrap());
        let metrics = format!("http://{}", ml.local_addr().unwrap());
        cfg.sfu.enabled = true;
        cfg.sfu.max_rooms = max_rooms;
        cfg.sfu.max_participants_per_room = 16;
        cfg.sfu.join_token_ttl_secs = 300;
        cfg.sfu.empty_room_timeout_secs = 60;
        (cfg.sfu.udp_port_min, cfg.sfu.udp_port_max) = (0, 0);
        let clk = Arc::new(FixedClock::new(chrono::Utc::now()));
        let st = AppState::build_with_clock(pool.clone(), &cfg, clk.clone() as _, false)
            .await
            .unwrap();
        // Ensure daily message partitions exist before test inserts.
        let _gc_res = st.ttl_gc.run_cycle().await;
        let gw = RunningGateway::start(st, &cfg, hl, ml, false, false)
            .await
            .unwrap();
        let http = Client::builder().no_proxy().build().unwrap();
        let url = cfg.public_base_url;
        Some(Self {
            gw,
            http,
            url,
            metrics,
            clk,
            pool,
            _dir: dir,
        })
    }

    pub(crate) async fn seed(&self, count: usize) -> Vec<Usr> {
        let (now, codec) = (self.clk.now_unix_secs(), &self.gw.state.jwt.jwt_codec);
        let (mut ui, mut di, mut out) = (vec![], vec![], vec![]);
        for _ in 0..count {
            let (uid, did) = (Uuid::now_v7(), Uuid::now_v7());
            let tok = codec
                .issue_access_token(uid, did, 1, now, ACCESS_TOKEN_TTL_SECS)
                .unwrap();
            ui.push(uid);
            di.push(did);
            out.push((uid, did, tok.expose().clone()));
        }
        let sql = "WITH u AS (INSERT INTO users (id,username,email,password_hash,display_name,status) SELECT d.i,'u_'||substr(replace(d.i::text,'-',''),13,20),d.i::text||'@t.test','x','u','ACTIVE' FROM UNNEST($1::UUID[],$2::UUID[]) AS d(i,d) RETURNING id) INSERT INTO user_devices (id,user_id,device_name,platform,app_version,session_ver,refresh_token_family_id) SELECT p.d,u.id,'t','LINUX','0.3.0',1,gen_random_uuid() FROM UNNEST($1::UUID[],$2::UUID[]) AS p(i,d) JOIN u ON u.id=p.i";
        sqlx::query(sql)
            .bind(&ui)
            .bind(&di)
            .execute(&self.pool)
            .await
            .unwrap();
        out
    }

    pub(crate) async fn ws(&self, u: &Usr) -> WsConn {
        let deps = Arc::clone(&self.gw.state.ws_deps);
        WsConn::connect(deps, &u.2, u.1, proto::Platform::Linux).await
    }

    pub(crate) async fn req(
        &self,
        m: Method,
        url: &str,
        tok: &str,
        body: Option<Value>,
    ) -> (u16, String) {
        let mut rb = self.http.request(m, url);
        if !tok.is_empty() {
            rb = rb.header("authorization", format!("Bearer {tok}"));
        }
        if let Some(val) = body {
            rb = rb.json(&val);
        }
        let res = rb.send().await.unwrap();
        (res.status().as_u16(), res.text().await.unwrap())
    }

    pub(crate) async fn post(&self, path: &str, u: &Usr, b: Value) -> (u16, Value) {
        let full = format!("{}{path}", self.url);
        let (st, txt) = self.req(Method::POST, &full, &u.2, Some(b)).await;
        (st, serde_json::from_str(&txt).unwrap())
    }

    pub(crate) async fn tok(&self, call: &str, conv: Uuid, u: &Usr, ttl: u64) -> (u16, Value) {
        let b = json!({"conversation_id": conv, "can_publish": true, "can_screen_share": true, "ttl_secs": ttl});
        self.post(&format!("/api/v1/calls/{call}/sfu-token"), u, b)
            .await
    }

    pub(crate) async fn conv(&self, owner: &Usr, kind: &str, members: &[Uuid]) -> Uuid {
        let b = json!({"conv_type": kind, "title": "SFU", "member_user_ids": members});
        let (st, r) = self.post("/api/v1/conversations", owner, b).await;
        assert_eq!(st, 201, "{r}");
        let id = r["id"].as_str().unwrap();
        Uuid::parse_str(id).unwrap()
    }

    pub(crate) async fn done(self, wss: Vec<WsConn>, convs: &[Uuid], users: &[Uuid]) {
        for ws in wss {
            ws.close().await;
        }
        let sql = "WITH m AS (DELETE FROM messages WHERE conversation_id=ANY($1)), c AS (DELETE FROM conversations WHERE id=ANY($1)) DELETE FROM users WHERE id=ANY($2)";
        // Best-effort cleanup of hermetic test rows before pool shutdown.
        let _cleanup_res = sqlx::query(sql)
            .bind(convs)
            .bind(users)
            .execute(&self.pool)
            .await;
        self.gw.shutdown("TEST_DONE").await;
    }
}

pub(crate) fn sfu_body(rm: &str, act: &str, body: &Value) -> B {
    let tok = body["call_join_token"].as_str().unwrap_or_default().into();
    let jp = serde_json::to_vec(body).unwrap();
    B::SfuControlRequest(proto::SfuControlRequest {
        room_id: rm.into(),
        action: act.into(),
        call_join_token: tok,
        json_params: jp,
    })
}

pub(crate) async fn ctrl(ws: &mut WsConn, id: u64, rm: &str, act: &str, body: Value) -> Value {
    ws.send(id, sfu_body(rm, act, &body)).await;
    let mut out = Value::Null;
    ws.wait(|c, b| matches!(b, B::SfuControlResponse(r) if c == id && r.action == act && { out = serde_json::from_slice(&r.json_result).unwrap(); true })).await;
    out
}

pub(crate) async fn join_with_header_token(
    ws: &mut WsConn,
    id: u64,
    rm: &str,
    tok: &str,
    body: Value,
) -> Value {
    let req = B::SfuControlRequest(proto::SfuControlRequest {
        room_id: rm.into(),
        action: "JOIN".into(),
        call_join_token: tok.into(),
        json_params: serde_json::to_vec(&body).unwrap(),
    });
    ws.send(id, req).await;
    let mut out = Value::Null;
    ws.wait(|c, b| matches!(b, B::SfuControlResponse(r) if c == id && r.action == "JOIN" && { out = serde_json::from_slice(&r.json_result).unwrap(); true })).await;
    out
}

pub(crate) async fn bind_udp_transport(
    ws: &mut WsConn,
    id: u64,
    rm: &str,
    dir: &str,
) -> (String, SocketAddr, UdpSocket) {
    bind_tr(ws, id, rm, dir).await
}

pub(crate) async fn send_recv_srtp(
    s: (&UdpSocket, &UdpSocket),
    to: SocketAddr,
    seq: u16,
    tag: &[u8],
) -> Option<Vec<u8>> {
    udp(s, to, seq, tag).await
}

pub(crate) fn srtp_frame(seq: u16, tag: &[u8]) -> Vec<u8> {
    pkt(seq, tag)
}

pub(crate) async fn verify_udp_and_controls(w0: &mut WsConn, w1: &mut WsConn, rm: &str) {
    let (ta, addr, sa) = bind_tr(w0, 101, rm, "send").await;
    let (tb, _, sb) = bind_tr(w1, 103, rm, "recv").await;
    let pp = json!({"transport_id": ta, "kind": "video", "ssrc": 0x1122_3344_u32});
    let prod = ctrl(w0, 105, rm, "PRODUCE", pp).await;
    let cp = json!({"transport_id": tb, "producer_id": prod["producer_id"]});
    let cons = ctrl(w1, 106, rm, "CONSUME", cp).await;
    let cid = cons["consumer_id"].as_str().unwrap();
    let got1 = udp((&sa, &sb), addr, 1, b"SRTP_1").await;
    assert_eq!(got1, Some(pkt(1, b"SRTP_1")));
    ctrl(w1, 107, rm, "PAUSE_CONSUMER", json!({"consumer_id": cid})).await;
    assert_eq!(udp((&sa, &sb), addr, 2, b"DROP").await, None);
    ctrl(w1, 108, rm, "RESUME_CONSUMER", json!({"consumer_id": cid})).await;
    let lay = json!({"consumer_id": cid, "estimated_downlink_kbps": 1500, "visibility": "visible", "is_active_speaker": true});
    ctrl(w1, 109, rm, "SET_LAYERS", lay).await;
    let got3 = udp((&sa, &sb), addr, 3, b"SRTP_3").await;
    assert_eq!(got3, Some(pkt(3, b"SRTP_3")));
}

pub(crate) async fn check_ops_and_admin(env: &SfuLiveEnv) {
    let rz = format!("{}/readyz", env.url);
    assert_eq!(env.req(Method::GET, &rz, "", None).await.0, 200);
    let mt = format!("{}/metrics", env.metrics);
    let (mst, mtxt) = env.req(Method::GET, &mt, "", None).await;
    assert!(mst == 200 && mtxt.contains("sfu_active_rooms") && mtxt.contains("sfu_active_workers"));
    let (mut cli, srv) = tokio::io::duplex(8192);
    let adm = Arc::clone(&env.gw.state.admin_socket);
    tokio::spawn(async move { chat_gateway::admin_socket::handle_admin_stream(srv, adm).await });
    let cmd = b"GET /admin/v1/stats HTTP/1.1\r\nHost: localhost\r\n\r\n";
    cli.write_all(cmd).await.unwrap();
    let mut raw = String::new();
    cli.read_to_string(&mut raw).await.unwrap();
    assert!(raw.contains("\"sfu_enabled\":true") && raw.contains("\"sfu_active_rooms\":1"));
}

pub(crate) async fn inv3p(
    ws_a: &mut WsConn,
    ws_c: &mut WsConn,
    corr: u64,
    cid: &str,
    uid: Uuid,
) -> String {
    let m = proto::CallInviteThirdParty {
        call_id: cid.into(),
        invite_user_ids: vec![uid.to_string()],
    };
    ws_a.send(corr, B::CallInviteThirdParty(m)).await;
    let mut up = String::new();
    ws_c.wait(|_, b| matches!(b, B::CallInvite(i) if { up.clone_from(&i.call_id); true }))
        .await;
    up
}

pub(crate) async fn ice(ws_a: &mut WsConn, ws_b: &mut WsConn, corr: u64, cid: &str, cnd: &str) {
    let m = proto::CallIceCandidate {
        call_id: cid.into(),
        candidate: cnd.into(),
        sdp_mid: "0".into(),
        sdp_mline_index: 0,
    };
    ws_a.send(corr, B::CallIceCandidate(m)).await;
    ws_b.wait(|_, b| matches!(b, B::CallIceCandidate(x) if x.call_id == cid && x.candidate == cnd))
        .await;
}

pub(crate) async fn ans(ws: &mut WsConn, corr: u64, cid: &str, did: Uuid) {
    let m = proto::CallAnswer {
        call_id: cid.into(),
        callee_device_id: did.to_string(),
        sdp_answer: "v=0".into(),
    };
    ws.send(corr, B::CallAnswer(m)).await;
}

fn pkt(seq: u16, tag: &[u8]) -> Vec<u8> {
    let mut out = b"\x91\xE0\x00\x01\x00\x00\xBB\x80\x11\x22\x33\x44\x10\x20\x30\x40".to_vec();
    out[2..4].copy_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&RFC8285_ONE_BYTE_PROFILE.to_be_bytes());
    out.extend_from_slice(b"\x00\x02\x10\x90\x20\x22\x00\x00\x00\x00");
    out.extend_from_slice(tag);
    out
}

async fn udp(s: (&UdpSocket, &UdpSocket), to: SocketAddr, seq: u16, tag: &[u8]) -> Option<Vec<u8>> {
    s.0.send_to(&pkt(seq, tag), to).await.unwrap();
    let mut buf = [0_u8; 256];
    let r = tokio::time::timeout(Duration::from_millis(250), s.1.recv_from(&mut buf)).await;
    r.ok().map(|v| buf[..v.unwrap().0].to_vec())
}

async fn bind_tr(ws: &mut WsConn, id: u64, rm: &str, dir: &str) -> (String, SocketAddr, UdpSocket) {
    let tr = ctrl(ws, id, rm, "CREATE_TRANSPORT", json!({"direction": dir})).await;
    let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let tid = &tr["transport_id"];
    let p = json!({"transport_id": tid, "remote_ip": "127.0.0.1", "remote_port": sock.local_addr().unwrap().port()});
    ctrl(ws, id + 1, rm, "CONNECT_TRANSPORT", p).await;
    let ip = tr["local_ip"].as_str().unwrap();
    let addr = format!("{ip}:{}", tr["local_port"]).parse().unwrap();
    (tid.as_str().unwrap().into(), addr, sock)
}
