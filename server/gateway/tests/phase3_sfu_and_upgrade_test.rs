//! Live PG18 tests: Phase 3 SFU tokens, cap 16, UDP SRTP, `< 3s` kick, `60s` reaper & MBB (`WP-28a`).
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::too_many_lines)]

mod common;

use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use reqwest::Method;
use serde_json::{Value, json};
use uuid::Uuid;

use chat_proto::v1::{self as proto, wire_payload::Body as B};
use chat_sfu_node::SfuMediaBackend as _;

use common::sfu_live_fixtures::{
    SfuLiveEnv, ans, check_ops_and_admin, ctrl, ice, inv3p, sfu_body, verify_udp_and_controls,
};
use common::ws_client::WsConn;

#[tokio::test]
async fn sfu_token_capacity_16_udp_forwarding_kick_reaper_and_restart_live_pg() {
    // Arrange
    let Some(env) = SfuLiveEnv::spawn(10).await else {
        return;
    };
    let users = env.seed(18).await;
    let mids: Vec<Uuid> = users[1..17].iter().map(|usr| usr.0).collect();
    let conv_id = env.conv(&users[0], "GROUP", &mids).await;
    let call_id = format!("sfu-live-{}", Uuid::now_v7().simple());
    assert_eq!(env.tok(&call_id, conv_id, &users[17], 300).await.0, 403);

    // Act 1: 16 peers fetch EdDSA CallJoinToken (<= 300s) and join SFU room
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

    // Assert 1: 17th participant rejected with 409 ROOM_CAPACITY_REACHED
    let add_p = format!("/api/v1/conversations/{conv_id}/members");
    let add_b = json!({"user_ids": [users[17].0]});
    assert_eq!(env.post(&add_p, &users[0], add_b).await.0, 200);
    let (st17, err17) = env.tok(&call_id, conv_id, &users[17], 300).await;
    assert_eq!(st17, 409);
    assert_eq!(err17["error_code"], "ROOM_CAPACITY_REACHED");

    // Act & Assert 2: UDP SRTP forwarding, pause/resume/set-layers, /readyz, /metrics & admin stats
    let (head, rest) = conns.split_at_mut(1);
    verify_udp_and_controls(&mut head[0], &mut rest[0], &rm).await;
    check_ops_and_admin(&env).await;

    // Act & Assert 3: mid-call member removal kicks peer < 3s and blocks reconnect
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

    // Act & Assert 4: worker restart emits bounded ReconnectMedia; 60s empty-room reaper cleans up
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
    // Arrange
    let Some(env) = SfuLiveEnv::spawn(1).await else {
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

    // Act & Assert 1: decline rolls back upgrade and keeps P2P ICE alive
    let up1 = inv3p(&mut wa, &mut wc, 3, &cid, carol.0).await;
    let rej = proto::CallReject {
        call_id: up1,
        reason: "DECLINED".into(),
    };
    wc.send(4, B::CallReject(rej)).await;
    ice(&mut wa, &mut wb, 5, &cid, "cand:reject").await;

    // Act & Assert 2: 45s timeout rolls back upgrade and keeps P2P ICE alive
    let _up2 = inv3p(&mut wa, &mut wc, 6, &cid, carol.0).await;
    env.clk.advance_secs(46);
    env.gw.state.call_signaling.sweep_expired_ringing().await;
    ice(&mut wa, &mut wb, 7, &cid, "cand:timeout").await;

    // Act & Assert 3: SFU capacity reached rolls back upgrade and keeps P2P ICE alive
    let up3 = inv3p(&mut wa, &mut wc, 8, &cid, carol.0).await;
    let fill_conv = env.conv(alice, "GROUP", &[bob.0]).await;
    let (st, fj) = env.tok("fill", fill_conv, alice, 120).await;
    assert_eq!(st, 200);
    ans(&mut wc, 9, &up3, carol.1).await;
    wc.wait(|_, msg| matches!(msg, B::ErrorFrame(err) if err.code == proto::ErrorCode::RoomCapacityReached as i32)).await;
    ice(&mut wa, &mut wb, 10, &cid, "cand:cap").await;

    // Act & Assert 4: once capacity frees, Make-Before-Break upgrades all 3 peers to SFU
    let rm = fj["room_id"].as_str().unwrap();
    env.gw
        .state
        .sfu_tracked_backend
        .close_room(rm)
        .await
        .unwrap();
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
