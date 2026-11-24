//! Phase 4 independent `AppSec` & STRIDE abuse-case integration tests on live PG18 (`WP-41`):
//! SFU cross-peer `CLOSE_PRODUCER` BOLA, `SEC-G2-L01` TURN IP-binding & SSRF, E2EE `PreKey` &
//! `sender-keys` BOLA, Zero-PII Telemetry + `12/min` GCRA + log hygiene, and `SEC-G2-L03` AEAD.

mod common;

use std::{
    error::Error,
    io,
    net::{IpAddr, Ipv4Addr},
    sync::{Arc, Mutex, OnceLock},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer as _, SigningKey};
use reqwest::Method;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

use chat_common::backup_aead::{BackupKdfParams, open_file, seal_file};
use chat_common::clock::Clock as _;
use chat_common::security::Redacted;
use chat_common::turn_binding::{TurnIpBindingScope, verify_turn_username_ip_binding};
use chat_gateway::{
    app::RunningGateway,
    modules::calls::is_forbidden_turn_peer_ip,
    state::{AppState, GatewayConfig},
};
use chat_proto::v1::{self as proto, ErrorCode, wire_payload::Body};

use common::sfu_live_fixtures::{
    SfuLiveEnv, Usr, bind_udp_transport, ctrl, join_with_header_token, send_recv_srtp, sfu_body,
};
use common::{TestGateway, database_url_from_env, require_live_services, ws_client::WsConn};

type Res<T = ()> = Result<T, Box<dyn Error>>;

const TURN_SECRET: &str = "p4-turn-secret-9911-do-not-log";
const TURN_SALT: &str = "p4-turn-ip-salt-7722-do-not-log";
const BACKUP_PASS: &str = "p4-backup-passphrase-5533-do-not-log";
const PUB_IP: &str = "203.0.113.42";
const SSRF_IPS: &str = "127.0.0.1,10.0.0.1,172.16.0.1,192.168.1.1,169.254.169.254,\
    100.64.0.1,::1,fe80::1,fd00::1,::ffff:127.0.0.1,::ffff:169.254.169.254";

struct Sink(Arc<Mutex<Vec<u8>>>);

impl io::Write for Sink {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if let Ok(mut g) = self.0.lock() {
            g.extend_from_slice(b);
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn log_sink() -> &'static Arc<Mutex<Vec<u8>>> {
    static SINK: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    SINK.get_or_init(|| {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let wb = Arc::clone(&buf);
        let sub = tracing_subscriber::fmt()
            .json()
            .with_writer(move || Sink(Arc::clone(&wb)))
            .finish();
        let _ = tracing::subscriber::set_global_default(sub);
        buf
    })
}

async fn finish_sfu(env: SfuLiveEnv, wss: Vec<WsConn>, convs: &[Uuid], uids: &[Uuid]) {
    let q = "DELETE FROM audit_logs WHERE actor_user_id=ANY($1)";
    let _ = sqlx::query(q).bind(uids).execute(&env.pool).await;
    env.done(wss, convs, uids).await;
}

async fn ws_err(ws: &mut WsConn, corr: u64, body: Body, code: ErrorCode) {
    ws.send(corr, body).await;
    let code_i32 = code as i32;
    ws.wait(|c, b| matches!(b, Body::ErrorFrame(e) if c == corr && e.code == code_i32))
        .await;
}

fn turn_ok(u: &str, ip: IpAddr, now: i64, salt: &Redacted<String>) -> Res<bool> {
    let sc = TurnIpBindingScope::ExactIp;
    Ok(verify_turn_username_ip_binding(u, ip, now, Some(salt), sc)?)
}

async fn put_pk(env: &SfuLiveEnv, u: &Usr, rng: std::ops::Range<u32>, bad: bool) -> (u16, Value) {
    let sk = SigningKey::from_bytes(&[11; 32]);
    let spk = [20_u8; 32];
    let mut msg = Vec::from(&b"chat-e2ee-v1-signed-prekey\x00\x00\x00\x01"[..]);
    msg.extend_from_slice(&spk);
    let sig = if bad {
        [0xEE_u8; 64]
    } else {
        sk.sign(&msg).to_bytes()
    };
    let opks: Vec<Value> = rng
        .map(|id| {
            let mut k = [0_u8; 32];
            if let Some(h) = k.get_mut(..4) {
                h.copy_from_slice(&id.to_be_bytes());
            }
            json!({"key_id": id, "public_key_b64": STANDARD.encode(k)})
        })
        .collect();
    let (vk, dh) = (
        STANDARD.encode(sk.verifying_key().to_bytes()),
        STANDARD.encode([16_u8; 32]),
    );
    let (spk_b64, sig_b64) = (STANDARD.encode(spk), STANDARD.encode(sig));
    let spk_j = json!({"key_id": 1, "public_key_b64": spk_b64, "signature_b64": sig_b64});
    let body = json!({
        "identity_key_pub_b64": vk, "identity_dh_pub_b64": dh,
        "registration_id": 7, "signed_prekey": spk_j, "one_time_prekeys": opks
    });
    let ep = format!("{}/api/v1/e2ee/keys/prekey-bundle", env.url);
    let (st, txt) = env.req(Method::PUT, &ep, &u.2, Some(body)).await;
    (st, serde_json::from_str(&txt).unwrap_or_else(|_| json!({})))
}

async fn spawn_turn_tel_on(base: &SfuLiveEnv) -> Res<(RunningGateway, String, TempDir)> {
    let dir = TempDir::new()?;
    let hl = TcpListener::bind("127.0.0.1:0").await?;
    let ml = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", hl.local_addr()?);
    let mut cfg = GatewayConfig::for_testing("postgres://unused/test", dir.path().to_path_buf());
    cfg.public_base_url.clone_from(&url);
    cfg.turn.shared_secret = Some(Redacted::new(TURN_SECRET.into()));
    cfg.region_media.turn_ip_binding_enabled = true;
    cfg.region_media.turn_ip_binding_salt = Some(Redacted::new(TURN_SALT.into()));
    cfg.telemetry.enabled = true;
    let st =
        AppState::build_with_clock(base.pool.clone(), &cfg, base.clk.clone() as _, false).await?;
    let gw = RunningGateway::start(st, &cfg, hl, ml, false, false).await?;
    Ok((gw, url, dir))
}

async fn check_turn_and_ssrf(base: &SfuLiveEnv, url: &str, tok: &str, now: i64) -> Res<String> {
    let ice_ep = format!("{url}/api/v1/calls/ice-servers");
    let resp = base
        .http
        .get(ice_ep)
        .header("authorization", TestGateway::bearer(tok))
        .header("x-real-ip", PUB_IP)
        .send()
        .await?;
    assert_eq!(resp.status().as_u16(), 200);
    let ice: Value = resp.json().await?;
    assert_eq!(
        ice.get("turn_client_ip_bound").and_then(Value::as_bool),
        Some(true)
    );
    let srv = ice.get("ice_servers").and_then(|v| v.get(1));
    let uname = srv
        .and_then(|s| s.get("username"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let cred = srv
        .and_then(|s| s.get("credential"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    assert!(!uname.is_empty() && !uname.contains(PUB_IP) && uname.split(':').count() == 3);

    let (salt, bad_s) = (Redacted::new(TURN_SALT.into()), Redacted::new("bad".into()));
    let (ok_ip, v6_ip): (IpAddr, IpAddr) = (PUB_IP.parse()?, "::ffff:203.0.113.42".parse()?);
    let spoof = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 99));
    assert!(turn_ok(uname, ok_ip, now, &salt)? && turn_ok(uname, v6_ip, now, &salt)?);
    assert!(!turn_ok(uname, spoof, now, &salt)? && !turn_ok(uname, ok_ip, now, &bad_s)?);
    assert!(!turn_ok(uname, ok_ip, now + 90_000, &salt)?);
    let stripped = uname.rsplit_once(':').map_or(uname, |(p, _)| p);
    assert!(!turn_ok(stripped, ok_ip, now, &salt)?);
    for ip in SSRF_IPS.split(',') {
        assert!(is_forbidden_turn_peer_ip(ip.parse()?));
    }
    assert!(!is_forbidden_turn_peer_ip(ok_ip));
    Ok(cred)
}

#[tokio::test]
async fn close_producer_bola_rejects_cross_peer_and_outsider_preserving_udp_live_pg18() -> Res {
    let Some(env) = SfuLiveEnv::spawn(4).await else {
        return Ok(());
    };
    let us = env.seed(3).await;
    let (al, bo, ma) = (&us[0], &us[1], &us[2]);
    let cid = env.conv(al, "GROUP", &[bo.0]).await;
    let q = "INSERT INTO conversation_e2ee_state \
             (conversation_id,e2ee_enabled,sframe_enabled,current_sframe_epoch) VALUES ($1,TRUE,TRUE,1)";
    sqlx::query(q).bind(cid).execute(&env.pool).await?;

    let (_, ta) = env.tok("c-bola", cid, al, 180).await;
    assert_eq!(ta["sframe_required"].as_bool(), Some(true));
    let rm = ta["room_id"].as_str().expect("rm");
    let ja = ta["call_join_token"].as_str().expect("ja");
    let rb = json!({"conversation_id": cid, "room_id": rm, "can_publish": true});
    let (_, tb) = env.post("/api/v1/calls/c-bola/sfu-token", bo, rb).await;
    let jb = tb["call_join_token"].as_str().expect("jb");

    let (mut wa, mut wb, mut wm) = (env.ws(al).await, env.ws(bo).await, env.ws(ma).await);
    let _ = join_with_header_token(&mut wa, 1, rm, ja, json!({})).await;
    let _ = join_with_header_token(&mut wb, 2, rm, jb, json!({})).await;
    let (tid_a, addr, sa) = bind_udp_transport(&mut wa, 10, rm, "send").await;
    let (tid_b, _, sb) = bind_udp_transport(&mut wb, 12, rm, "recv").await;
    let ssrc = 0x1122_3344_u32;
    let pp = json!({"transport_id":tid_a,"kind":"video","source_kind":"screen_share","ssrc":ssrc});
    let prod = ctrl(&mut wa, 14, rm, "PRODUCE", pp).await;
    let pid = prod["producer_id"].as_str().expect("pid");
    let c_arg = json!({"transport_id": tid_b, "producer_id": pid});
    let _ = ctrl(&mut wb, 15, rm, "CONSUME", c_arg).await;
    assert!(send_recv_srtp((&sa, &sb), addr, 1, b"S1").await.is_some());

    let cp = json!({"producer_id": pid});
    let b_cp = sfu_body(rm, "CLOSE_PRODUCER", &cp);
    ws_err(&mut wm, 20, b_cp.clone(), ErrorCode::Forbidden).await;
    ws_err(&mut wb, 21, b_cp, ErrorCode::Forbidden).await;
    assert!(send_recv_srtp((&sa, &sb), addr, 2, b"S2").await.is_some());
    let r_cp = ctrl(&mut wa, 22, rm, "CLOSE_PRODUCER", cp).await;
    assert_eq!(r_cp["closed"], true);
    wb.wait(|_, f| matches!(f, Body::SfuEvent(ev) if ev.event_type == "PRODUCER_CLOSED"))
        .await;
    assert!(send_recv_srtp((&sa, &sb), addr, 3, b"S3").await.is_none());
    finish_sfu(env, vec![wa, wb, wm], &[cid], &[al.0, bo.0, ma.0]).await;
    Ok(())
}

#[tokio::test]
async fn e2ee_prekey_forgery_exhaustion_blocks_and_sender_key_bola_rejected_live_pg18() -> Res {
    let Some(env) = SfuLiveEnv::spawn(2).await else {
        return Ok(());
    };
    let us = env.seed(3).await;
    let (al, bo, ma) = (&us[0], &us[1], &us[2]);
    assert_eq!(put_pk(&env, bo, 1..4, true).await.0, 400);
    assert_eq!(put_pk(&env, bo, 1..103, false).await.0, 400);
    assert_eq!(put_pk(&env, bo, 1..101, false).await.0, 200);
    assert_eq!(put_pk(&env, bo, 101..201, false).await.0, 200);
    let (st_c, cj) = put_pk(&env, bo, 201..202, false).await;
    assert_eq!((st_c, &cj["error_code"]), (429, &json!("QUOTA_EXCEEDED")));

    let blk = json!({"blocked_user_id": al.0});
    assert_eq!(env.post("/api/v1/users/blocks", bo, blk).await.0, 201);
    let bp = format!("{}/api/v1/e2ee/users/{}/prekey-bundle", env.url, bo.0);
    assert_eq!(env.req(Method::GET, &bp, &al.2, None).await.0, 403);

    let cid = env.conv(al, "GROUP", &[]).await;
    let sk = format!("/api/v1/e2ee/conversations/{cid}/sender-keys");
    let dm = json!({"recipient_user_id": ma.0, "recipient_device_id": ma.1, "encrypted_sender_key_b64": "aw=="});
    let bad_sk = json!({"key_generation": 1, "sframe_epoch": 1, "enable_e2ee": true, "enable_sframe": true, "distributions": [dm]});
    assert_eq!(env.post(&sk, al, bad_sk).await.0, 403);
    let sk_url = format!("{}{sk}", env.url);
    assert_eq!(env.req(Method::GET, &sk_url, &ma.2, None).await.0, 403);

    let da = json!({"recipient_user_id": al.0, "recipient_device_id": al.1, "encrypted_sender_key_b64": "aw=="});
    let ok_sk = json!({"key_generation": 1, "sframe_epoch": 1, "enable_e2ee": true, "enable_sframe": true, "distributions": [da]});
    assert_eq!(env.post(&sk, al, ok_sk).await.0, 201);
    let mut wa = env.ws(al).await;
    let plain = proto::SendMessageRequest {
        conversation_id: cid.to_string(),
        client_msg_id: Uuid::now_v7().to_string(),
        msg_type: proto::MessageType::Text as i32,
        body_text: "plaintext-downgrade".to_owned(),
        ..Default::default()
    };
    let p_body = Body::SendMessageRequest(plain);
    ws_err(&mut wa, 30, p_body, ErrorCode::InvalidInput).await;
    finish_sfu(env, vec![wa], &[cid], &[al.0, bo.0, ma.0]).await;
    Ok(())
}

#[tokio::test]
async fn turn_ip_binding_ssrf_and_telemetry_pii_gcra_zero_pii_logs_live_pg18() -> Res {
    let sink = log_sink();
    let Some(base) = SfuLiveEnv::spawn(1).await else {
        return Ok(());
    };
    let us = base.seed(2).await;
    let (al, bo) = (&us[0], &us[1]);
    let (gw, url, _dir) = spawn_turn_tel_on(&base).await?;
    let now = base.clk.now_unix_secs();
    let cred = check_turn_and_ssrf(&base, &url, &al.2, now).await?;

    let ver = format!("0.4.{}", &al.0.simple().to_string()[24..]);
    let (tp, ms) = (format!("{url}/api/v1/telemetry/client-events"), now * 1000);
    let ev = json!([{"event_kind": "COLD_START", "recorded_at_ms": ms, "cold_start_ms": 250}]);
    let p1 = json!({"schema_version":1,"sample_rate_bps":1000,"platform":"LINUX","app_version":ver,"user_id":al.0,"events":ev});
    assert_eq!(base.req(Method::POST, &tp, &al.2, Some(p1)).await.0, 400);
    let p2 = json!({"schema_version":1,"sample_rate_bps":1000,"platform":"LINUX","app_version":ver,"events":[{"event_kind":"COLD_START","recorded_at_ms":ms,"email":"a@b.c"}]});
    assert_eq!(base.req(Method::POST, &tp, &al.2, Some(p2)).await.0, 400);

    let ok = json!({"schema_version":1,"sample_rate_bps":1000,"platform":"LINUX","app_version":ver,"region_hint":"ap-southeast","transport_mode":"QUIC","events":ev});
    for _ in 0..12 {
        let r = base.req(Method::POST, &tp, &bo.2, Some(ok.clone())).await;
        assert_eq!(r.0, 202);
    }
    let (st_13, txt_13) = base.req(Method::POST, &tp, &bo.2, Some(ok)).await;
    assert_eq!(st_13, 429, "{txt_13}");

    let logs = String::from_utf8(sink.lock().expect("lock").clone())?;
    for m in [
        al.2.as_str(),
        bo.2.as_str(),
        TURN_SECRET,
        TURN_SALT,
        cred.as_str(),
        PUB_IP,
    ] {
        assert!(!logs.contains(m), "Zero-PII log leak detected");
    }
    let _ = sqlx::query("DELETE FROM telemetry_client_events WHERE app_version=$1")
        .bind(&ver)
        .execute(&base.pool)
        .await;
    let _ = gw.shutdown("P4_DONE").await;
    finish_sfu(base, vec![], &[], &[al.0, bo.0]).await;
    Ok(())
}

#[tokio::test]
async fn backup_aead_seal_and_open_file_reject_single_byte_tampering_and_truncation() -> Res {
    if database_url_from_env().is_none() {
        assert!(!require_live_services());
        return Ok(());
    }
    let dir = TempDir::new()?;
    let (plain, sealed) = (dir.path().join("dump.sql"), dir.path().join("dump.cbkp"));
    let data: Vec<u8> = (0..150_000_u32)
        .map(|i| u8::try_from(i % 251).unwrap_or(0))
        .collect();
    std::fs::write(&plain, &data)?;
    let pass = Redacted::new(BACKUP_PASS.into());
    let bad = Redacted::new("bad".into());
    let sum = seal_file(&plain, &sealed, &pass, BackupKdfParams::fast_for_tests())?;
    assert_eq!((sum.plaintext_bytes, sum.chunk_count), (150_000, 3));
    let raw = std::fs::read(&sealed)?;

    let offs = [Some(24_usize), Some(64), Some(raw.len() - 1), None];
    for (i, off) in offs.into_iter().enumerate() {
        let mut buf = off.map_or_else(|| raw[..raw.len() - 32].to_vec(), |_| raw.clone());
        if let Some(idx) = off {
            buf[idx] ^= 0x01;
        }
        let bi = dir.path().join(format!("t{i}.in"));
        let bo = dir.path().join(format!("t{i}.out"));
        std::fs::write(&bi, &buf)?;
        assert!(open_file(&bi, &bo, &pass).is_err() && !bo.exists());
    }
    let wo = dir.path().join("wrong.out");
    assert!(open_file(&sealed, &wo, &bad).is_err() && !wo.exists());
    let ok = dir.path().join("ok.sql");
    open_file(&sealed, &ok, &pass)?;
    assert_eq!(std::fs::read(&ok)?, data);
    Ok(())
}
