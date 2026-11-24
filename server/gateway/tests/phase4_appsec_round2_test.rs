//! Phase 4 Round 2 independent `AppSec` verification tests on live PG18 (`WP-41`):
//! verifies Wave 4A.1 fixes for `SEC-G4-M02` (`ClusterConfig` secret enforcement + `ClusterBroker`
//! mandatory HMAC-SHA256 & `<= 60_000 ms` replay window) and `SEC-G4-L01` (all-`MessageType`
//! plaintext `body_text` rejection in E2EE-enabled conversations).

mod common;

use std::{
    collections::HashMap,
    error::Error,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use chrono::{TimeZone as _, Utc};
use serde_json::json;
use tokio::{io::AsyncWriteExt as _, net::TcpStream, time::timeout};
use uuid::Uuid;

use chat_common::{
    clock::FixedClock,
    config::ClusterConfig,
    security::{Redacted, compute_hmac_sha256},
};
use chat_proto::v1::{self as proto, ErrorCode, MessageType, wire_payload::Body};
use chat_sync_engine::broker::{
    BrokerEvent, BrokerTopic, ClusterBroker, ClusterBrokerConfig, MessageBroker as _,
};

use common::{
    database_url_from_env, require_live_services, sfu_live_fixtures::SfuLiveEnv, ws_client::WsConn,
};

type Res<T = ()> = Result<T, Box<dyn Error>>;

const GOOD_SECRET: &str = "p4-r2-cluster-hmac-secret-0123456789ab";
const BAD_SECRET: &str = "p4-r2-cluster-wrong-secret-9876543210fe";
const FIXED_MS: i64 = 1_760_000_000_000;

fn loopback_any() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

fn build_cluster_revocation_wire(
    origin: &str,
    ts_ms: i64,
    reason: &str,
    secret: Option<&[u8]>,
) -> Vec<u8> {
    let uid = Uuid::from_bytes([0xAA; 16]);
    let did = Uuid::from_bytes([0xBB; 16]);
    let r_bytes = reason.as_bytes();
    let r_len = u16::try_from(r_bytes.len()).unwrap_or(0);
    let mut ev = Vec::with_capacity(38 + r_bytes.len());
    ev.extend_from_slice(uid.as_bytes());
    ev.extend_from_slice(did.as_bytes());
    ev.extend_from_slice(&2_u32.to_be_bytes());
    ev.extend_from_slice(&r_len.to_be_bytes());
    ev.extend_from_slice(r_bytes);

    let o_bytes = origin.as_bytes();
    let o_len = u16::try_from(o_bytes.len()).unwrap_or(0);
    let ev_len = u32::try_from(ev.len()).unwrap_or(0);
    let mut body = Vec::with_capacity(64 + o_bytes.len() + ev.len());
    body.push(1_u8);
    body.push(u8::from(secret.is_some()));
    body.extend_from_slice(&o_len.to_be_bytes());
    body.extend_from_slice(o_bytes);
    body.extend_from_slice(&ts_ms.to_be_bytes());
    body.push(3_u8);
    body.push(8_u8);
    body.extend_from_slice(&ev_len.to_be_bytes());
    body.extend_from_slice(&ev);
    if let Some(key) = secret {
        let tag = compute_hmac_sha256(key, &body);
        body.extend_from_slice(&tag);
    }

    let f_len = u32::try_from(body.len()).unwrap_or(0);
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&f_len.to_be_bytes());
    out.extend_from_slice(&body);
    out
}

async fn assert_cluster_secret_guards() -> Res {
    let bad_secrets = [
        None,
        Some("short-31-byte-cluster-secret-01"),
        Some("   padded-short-secret   "),
        Some("CHANGE_ME_CLUSTER_SECRET_0123456789ABCDEF"),
        Some("prod_change_me_cluster_secret_0123456789"),
    ];
    for candidate in bad_secrets {
        let mut map = HashMap::from([
            ("CLUSTER_ENABLED", "true".to_owned()),
            ("CLUSTER_BROKER_LISTEN_ADDR", "127.0.0.1:7422".to_owned()),
        ]);
        if let Some(s) = candidate {
            map.insert("CLUSTER_SHARED_SECRET", s.to_owned());
        }
        assert!(ClusterConfig::from_lookup(&|k| map.get(k).cloned()).is_err());

        let mut cfg = ClusterBrokerConfig::new("n-bad", loopback_any(), Vec::new());
        cfg.shared_secret = candidate.map(|s| Redacted::new(s.to_owned()));
        assert!(ClusterBroker::bind(cfg).await.is_err());
    }

    let ok_map = HashMap::from([
        ("CLUSTER_ENABLED", "true".to_owned()),
        ("CLUSTER_BROKER_LISTEN_ADDR", "127.0.0.1:7422".to_owned()),
        ("CLUSTER_SHARED_SECRET", GOOD_SECRET.to_owned()),
    ]);
    assert!(ClusterConfig::from_lookup(&|k| ok_map.get(k).cloned()).is_ok());
    Ok(())
}

async fn ws_expect_invalid_input(ws: &mut WsConn, corr: u64, req: proto::SendMessageRequest) {
    ws.send(corr, Body::SendMessageRequest(req)).await;
    let inv = ErrorCode::InvalidInput as i32;
    ws.wait(|c, b| matches!(b, Body::ErrorFrame(e) if c == corr && e.code == inv))
        .await;
}

#[tokio::test]
async fn sec_g4_m02_cluster_secret_enforcement_and_tcp_hmac_replay_rejection_live_pg18() -> Res {
    if database_url_from_env().is_none() {
        assert!(!require_live_services());
        return Ok(());
    }
    assert_cluster_secret_guards().await?;

    let fixed_dt = Utc
        .timestamp_millis_opt(FIXED_MS)
        .single()
        .ok_or("invalid FIXED_MS")?;
    let clock = Arc::new(FixedClock::new(fixed_dt));
    let mut cfg = ClusterBrokerConfig::new("node-victim", loopback_any(), Vec::new());
    cfg.shared_secret = Some(Redacted::new(GOOD_SECRET.to_owned()));
    let victim = ClusterBroker::bind_with_clock(cfg, clock).await?;
    let mut sub = victim.subscribe(BrokerTopic::SessionRevocations).await?;

    let mut oversize = TcpStream::connect(victim.local_addr()).await?;
    oversize.write_all(&(262_145_u32).to_be_bytes()).await?;
    oversize.flush().await?;

    let mut peer = TcpStream::connect(victim.local_addr()).await?;
    let (ok_k, bad_k) = (Some(GOOD_SECRET.as_bytes()), Some(BAD_SECRET.as_bytes()));
    let frames = [
        build_cluster_revocation_wire("atk-u", FIXED_MS, "FORGED_UNSIGNED", None),
        build_cluster_revocation_wire("atk-k", FIXED_MS, "FORGED_BAD_KEY", bad_k),
        build_cluster_revocation_wire("atk-r", FIXED_MS - 60_001, "FORGED_REPLAY", ok_k),
        build_cluster_revocation_wire("atk-f", FIXED_MS + 60_001, "FORGED_FUTURE", ok_k),
        build_cluster_revocation_wire("node-ok", FIXED_MS - 60_000, "LEGIT_OK", ok_k),
    ];
    for raw in &frames {
        peer.write_all(raw).await?;
    }
    peer.flush().await?;

    let recv_res = timeout(Duration::from_secs(2), sub.recv()).await?;
    let delivered = recv_res.map_err(|e| format!("{e:?}"))?;
    assert!(matches!(
        delivered.event,
        BrokerEvent::SessionRevoked(ref sig) if sig.reason == "LEGIT_OK"
    ));
    victim.shutdown();
    Ok(())
}

#[tokio::test]
async fn sec_g4_l01_e2ee_room_blocks_plaintext_body_across_all_message_types_live_pg18() -> Res {
    let Some(env) = SfuLiveEnv::spawn(2).await else {
        return Ok(());
    };
    let us = env.seed(1).await;
    let Some(al) = us.first() else {
        return Err("missing seeded user".into());
    };
    let cid = env.conv(al, "GROUP", &[]).await;
    let sk_ep = format!("/api/v1/e2ee/conversations/{cid}/sender-keys");
    let dist = json!({"recipient_user_id": al.0, "recipient_device_id": al.1, "encrypted_sender_key_b64": "aw=="});
    let sk_req = json!({"key_generation": 1, "sframe_epoch": 1, "enable_e2ee": true, "enable_sframe": true, "distributions": [dist]});
    assert_eq!(env.post(&sk_ep, al, sk_req).await.0, 201);

    let mut wa = env.ws(al).await;
    let attempts = [
        (41_u64, MessageType::Text, String::new()),
        (42, MessageType::Media, Uuid::now_v7().to_string()),
        (43, MessageType::CallEvent, String::new()),
        (44, MessageType::SystemGroup, String::new()),
    ];
    for (corr, kind, media_id) in attempts {
        let req = proto::SendMessageRequest {
            conversation_id: cid.to_string(),
            client_msg_id: Uuid::now_v7().to_string(),
            msg_type: kind as i32,
            media_id,
            body_text: format!("plaintext-bypass-{corr}"),
            ..Default::default()
        };
        ws_expect_invalid_input(&mut wa, corr, req).await;
    }

    let plain_q =
        "SELECT COUNT(*) FROM messages WHERE conversation_id=$1 AND body_text IS NOT NULL";
    let (leaked,): (i64,) = sqlx::query_as(plain_q)
        .bind(cid)
        .fetch_one(&env.pool)
        .await?;
    assert_eq!(leaked, 0);

    let enc = proto::SendMessageRequest {
        conversation_id: cid.to_string(),
        client_msg_id: Uuid::now_v7().to_string(),
        msg_type: MessageType::Text as i32,
        e2ee_ciphertext: b"OPAQUE_E2EE_CIPHERTEXT_R2".to_vec(),
        ..Default::default()
    };
    wa.send(45, Body::SendMessageRequest(enc)).await;
    wa.wait(|c, b| c == 45 && matches!(b, Body::SendMessageAck(a) if a.seq_id >= 1))
        .await;

    let enc_q = "SELECT COUNT(*) FROM messages WHERE conversation_id=$1 AND body_text IS NULL AND e2ee_ciphertext IS NOT NULL";
    let (stored_enc,): (i64,) = sqlx::query_as(enc_q).bind(cid).fetch_one(&env.pool).await?;
    assert_eq!(stored_enc, 1);

    let _ = sqlx::query("DELETE FROM audit_logs WHERE actor_user_id=$1")
        .bind(al.0)
        .execute(&env.pool)
        .await;
    env.done(vec![wa], &[cid], &[al.0]).await;
    Ok(())
}
