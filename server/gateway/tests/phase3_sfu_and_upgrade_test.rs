//! Live PG18 tests: Phase 3 SFU tokens, cap 16, UDP SRTP, `< 3s` kick, `60s` reaper & MBB (`WP-28a`).
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::too_many_lines)]

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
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
use chat_sfu_node::{SfuMediaBackend as _, router::RFC8285_ONE_BYTE_PROFILE};
use common::{database_url_from_env, require_live_services, ws_client::WsConn};

type Usr = (Uuid, Uuid, String);

struct Env {
    gw: RunningGateway,
    http: Client,
    url: String,
    metrics: String,
    clk: Arc<FixedClock>,
    pool: PgPool,
    _dir: TempDir,
}

impl Env {
    async fn spawn(max_rooms: usize) -> Option<Self> {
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
        let _ = st.ttl_gc.run_cycle().await;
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

    async fn seed(&self, count: usize) -> Vec<Usr> {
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
        let q = sqlx::query(sql).bind(&ui).bind(&di);
        q.execute(&self.pool).await.unwrap();
        out
    }

    async fn ws(&self, u: &Usr) -> WsConn {
        let deps = Arc::clone(&self.gw.state.ws_deps);
        WsConn::connect(deps, &u.2, u.1, proto::Platform::Linux).await
    }

    async fn req(&self, m: Method, url: &str, tok: &str, body: Option<Value>) -> (u16, String) {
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

    async fn post(&self, path: &str, u: &Usr, b: Value) -> (u16, Value) {
        let full = format!("{}{path}", self.url);
        let (st, txt) = self.req(Method::POST, &full, &u.2, Some(b)).await;
        (st, serde_json::from_str(&txt).unwrap())
    }

    async fn tok(&self, call: &str, conv: Uuid, u: &Usr, ttl: u64) -> (u16, Value) {
        let b = json!({"conversation_id": conv, "can_publish": true, "can_screen_share": true, "ttl_secs": ttl});
        self.post(&format!("/api/v1/calls/{call}/sfu-token"), u, b)
            .await
    }

    async fn conv(&self, owner: &Usr, kind: &str, members: &[Uuid]) -> Uuid {
        let b = json!({"conv_type": kind, "title": "SFU", "member_user_ids": members});
        let (st, r) = self.post("/api/v1/conversations", owner, b).await;
        assert_eq!(st, 201, "{r}");
        let id = r["id"].as_str().unwrap();
        Uuid::parse_str(id).unwrap()
    }

    async fn done(self, wss: Vec<WsConn>, convs: &[Uuid], users: &[Uuid]) {
        for ws in wss {
            ws.close().await;
        }
        let sql = "WITH m AS (DELETE FROM messages WHERE conversation_id=ANY($1)), c AS (DELETE FROM conversations WHERE id=ANY($1)) DELETE FROM users WHERE id=ANY($2)";
        let q = sqlx::query(sql).bind(convs).bind(users);
        let _ = q.execute(&self.pool).await;
        self.gw.shutdown("TEST_DONE").await;
    }
}

fn sfu_body(rm: &str, act: &str, body: &Value) -> B {
    let tok = body["call_join_token"].as_str().unwrap_or_default().into();
    let jp = serde_json::to_vec(body).unwrap();
    B::SfuControlRequest(proto::SfuControlRequest {
        room_id: rm.into(),
        action: act.into(),
        call_join_token: tok,
        json_params: jp,
    })
}

async fn ctrl(ws: &mut WsConn, id: u64, rm: &str, act: &str, body: Value) -> Value {
    ws.send(id, sfu_body(rm, act, &body)).await;
    let mut out = Value::Null;
    ws.wait(|c, b| matches!(b, B::SfuControlResponse(r) if c == id && r.action == act && { out = serde_json::from_slice(&r.json_result).unwrap(); true })).await;
    out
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

async fn verify_udp_and_controls(w0: &mut WsConn, w1: &mut WsConn, rm: &str) {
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

async fn check_ops_and_admin(env: &Env) {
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

async fn inv3p(ws_a: &mut WsConn, ws_c: &mut WsConn, corr: u64, cid: &str, uid: Uuid) -> String {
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

async fn ice(ws_a: &mut WsConn, ws_b: &mut WsConn, corr: u64, cid: &str, cnd: &str) {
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

async fn ans(ws: &mut WsConn, corr: u64, cid: &str, did: Uuid) {
    let m = proto::CallAnswer {
        call_id: cid.into(),
        callee_device_id: did.to_string(),
        sdp_answer: "v=0".into(),
    };
    ws.send(corr, B::CallAnswer(m)).await;
}

#[tokio::test]
async fn sfu_token_capacity_16_udp_forwarding_kick_reaper_and_restart_live_pg() {
    let Some(env) = Env::spawn(10).await else {
        return;
    };
    let users = env.seed(18).await;
    let mids: Vec<Uuid> = users[1..17].iter().map(|usr| usr.0).collect();
    let conv_id = env.conv(&users[0], "GROUP", &mids).await;
    let call_id = format!("sfu-live-{}", Uuid::now_v7().simple());
    assert_eq!(env.tok(&call_id, conv_id, &users[17], 300).await.0, 403);
    let (mut conns, mut rm, mut k_tok) = (
        Vec::<WsConn>::with_capacity(16),
        String::new(),
        String::new(),
    );
    for (idx, usr) in users[..16].iter().enumerate() {
        let (st, tj) = env.tok(&call_id, conv_id, usr, 999).await;
        assert_eq!(st, 200);
        let jwt = tj["call_join_token"].as_str().unwrap();
        let seg = B64.decode(jwt.split('.').nth(1).unwrap()).unwrap();
        let clm: Value = serde_json::from_slice(&seg).unwrap();
        assert!(tj["expires_in_secs"].as_u64().unwrap() <= 300);
        assert!(clm["exp"].as_i64().unwrap() - clm["iat"].as_i64().unwrap() <= 300);
        rm = tj["room_id"].as_str().unwrap().into();
        if idx == 1 {
            k_tok = jwt.to_owned();
        }
        let mut ws = env.ws(usr).await;
        let jb = json!({"call_join_token": jwt});
        let res = ctrl(&mut ws, (idx + 1) as u64, &rm, "JOIN", jb).await;
        assert!(res["participant_count"] == idx + 1 && res["room_id"] == rm);
        let u = usr.0.to_string();
        for c in &mut conns {
            c.wait(|_, b| matches!(b, B::SfuEvent(ev) if ev.event_type == "PEER_JOINED" && ev.peer_user_id == u)).await;
        }
        conns.push(ws);
    }
    let add_p = format!("/api/v1/conversations/{conv_id}/members");
    let add_b = json!({"user_ids": [users[17].0]});
    assert_eq!(env.post(&add_p, &users[0], add_b).await.0, 200);
    let (st17, err17) = env.tok(&call_id, conv_id, &users[17], 300).await;
    assert_eq!(st17, 409);
    assert_eq!(err17["error_code"], "ROOM_CAPACITY_REACHED");

    let (head, rest) = conns.split_at_mut(1);
    verify_udp_and_controls(&mut head[0], &mut rest[0], &rm).await;
    check_ops_and_admin(&env).await;

    let (t0, kicked, st) = (Instant::now(), users[1].0, &env.gw.state);
    let p = format!("/api/v1/conversations/{conv_id}/members/{kicked}");
    let du = format!("{}{p}", env.url);
    let del = env.req(Method::DELETE, &du, &users[0].2, None).await;
    assert_eq!(del.0, 204);
    assert!(t0.elapsed() < Duration::from_secs(3));
    conns[0].wait(|_, b| matches!(b, B::SfuEvent(ev) if ev.event_type == "PEER_KICKED" && ev.peer_user_id == kicked.to_string())).await;

    let jb = json!({"call_join_token": k_tok});
    conns[1].send(200, sfu_body(&rm, "JOIN", &jb)).await;
    conns[1].wait(|corr, body| matches!(body, B::ErrorFrame(err) if corr == 200 && err.code == proto::ErrorCode::Forbidden as i32)).await;
    assert_eq!(env.tok(&call_id, conv_id, &users[1], 120).await.0, 403);

    let rs = st.restart_sfu_worker(0).await.unwrap() + st.restart_sfu_worker(1).await.unwrap();
    assert!(rs >= 1);
    conns[0].wait(|_, b| matches!(b, B::ReconnectMedia(r) if r.room_id == rm && r.reason == "SFU_WORKER_RESTART" && r.jitter_ms <= 2500)).await;
    for (idx, ws) in conns.iter_mut().enumerate().skip(2) {
        ctrl(ws, 300 + idx as u64, &rm, "LEAVE", json!({})).await;
    }
    env.clk.advance_secs(61);
    let reaped = st.call_signaling.reap_empty_sfu_rooms().await.unwrap();
    assert!(reaped.contains(&rm));
    assert_eq!(st.sfu_backend.metrics_snapshot().unwrap().active_rooms, 0);

    let uids: Vec<Uuid> = users.iter().map(|usr| usr.0).collect();
    env.done(conns, &[conv_id], &uids).await;
}

#[tokio::test]
async fn make_before_break_upgrade_and_rollbacks_keep_p2p_alive_live_pg() {
    let Some(env) = Env::spawn(1).await else {
        return;
    };
    let users = env.seed(3).await;
    let (alice, bob, carol) = (&users[0], &users[1], &users[2]);
    let conv_id = env.conv(alice, "DIRECT", &[bob.0]).await;
    let (mut wa, mut wb, mut wc) = (env.ws(alice).await, env.ws(bob).await, env.ws(carol).await);
    let cid = Uuid::now_v7().to_string();

    let inv = proto::CallInvite {
        call_id: cid.clone(),
        conversation_id: conv_id.to_string(),
        media_kind: proto::CallMediaKind::Video as i32,
        sdp_offer: "v=0".into(),
        ..proto::CallInvite::default()
    };
    wa.send(1, B::CallInvite(inv)).await;
    wb.expect_call("invite", &cid, "").await;
    ans(&mut wb, 2, &cid, bob.1).await;
    wa.expect_call("answer", &cid, "").await;

    let up1 = inv3p(&mut wa, &mut wc, 3, &cid, carol.0).await;
    let rej = proto::CallReject {
        call_id: up1,
        reason: "DECLINED".into(),
    };
    wc.send(4, B::CallReject(rej)).await;
    ice(&mut wa, &mut wb, 5, &cid, "cand:reject").await;

    let _ = inv3p(&mut wa, &mut wc, 6, &cid, carol.0).await;
    env.clk.advance_secs(46);
    env.gw.state.call_signaling.sweep_expired_ringing().await;
    ice(&mut wa, &mut wb, 7, &cid, "cand:timeout").await;

    let up3 = inv3p(&mut wa, &mut wc, 8, &cid, carol.0).await;
    let fill_conv = env.conv(alice, "GROUP", &[bob.0]).await;
    let (st, fj) = env.tok("fill", fill_conv, alice, 120).await;
    assert_eq!(st, 200);
    ans(&mut wc, 9, &up3, carol.1).await;
    wc.wait(|_, msg| matches!(msg, B::ErrorFrame(err) if err.code == proto::ErrorCode::RoomCapacityReached as i32)).await;
    ice(&mut wa, &mut wb, 10, &cid, "cand:cap").await;

    let rm = fj["room_id"].as_str().unwrap();
    let sfu = &env.gw.state.sfu_tracked_backend;
    sfu.close_room(rm).await.unwrap();
    let up4 = inv3p(&mut wa, &mut wc, 11, &cid, carol.0).await;
    ans(&mut wc, 12, &up4, carol.1).await;
    for (idx, ws) in [&mut wa, &mut wb, &mut wc].into_iter().enumerate() {
        let expect = if idx < 2 { cid.as_str() } else { up4.as_str() };
        let (mut sr, mut tok) = (String::new(), String::new());
        ws.wait(|_, m| matches!(m, B::CallUpgradeToSfu(up) if up.call_id == expect && { sr.clone_from(&up.room_id); tok.clone_from(&up.call_join_token); true })).await;
        let jb = json!({"call_join_token": tok});
        let res = ctrl(ws, 40 + idx as u64, &sr, "JOIN", jb).await;
        assert_eq!(res["room_id"], sr);
    }

    let (cs, uids) = ([conv_id, fill_conv], [alice.0, bob.0, carol.0]);
    env.done(vec![wa, wb, wc], &cs, &uids).await;
}
