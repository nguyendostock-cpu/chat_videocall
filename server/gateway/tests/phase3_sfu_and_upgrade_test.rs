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
    SfuLiveEnv, ans, bind_udp_transport, check_ops_and_admin, ctrl, ice, inv3p,
    join_with_header_token, send_recv_srtp, sfu_body, srtp_frame, verify_udp_and_controls,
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
    let (mut conns, mut rm, mut tok0, mut k_tok) = (
        Vec::<WsConn>::with_capacity(16),
        String::new(),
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
        if idx == 0 {
            tok0 = jwt.to_owned();
        }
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

    // Act & Assert 4 (BLK-G3-P3-01): worker restart -> ReconnectMedia -> re-JOIN without
    // call_join_token in json_params -> CREATE_TRANSPORT + PRODUCE on real chat-sfu-node.
    let rs = st.restart_sfu_worker(0).await.unwrap() + st.restart_sfu_worker(1).await.unwrap();
    assert!(rs >= 1);
    conns[0].wait(|_, b| matches!(b, B::ReconnectMedia(r) if r.room_id == rm && r.reason == "SFU_WORKER_RESTART" && r.jitter_ms <= 2500)).await;
    let re_body = json!({"device_id": users[0].1, "reconnect": true});
    let re_join = join_with_header_token(&mut conns[0], 250, &rm, &tok0, re_body).await;
    assert_eq!(re_join["room_id"], rm);
    let tr_re = ctrl(
        &mut conns[0],
        251,
        &rm,
        "CREATE_TRANSPORT",
        json!({"direction": "send"}),
    )
    .await;
    let pr_re = ctrl(
        &mut conns[0],
        252,
        &rm,
        "PRODUCE",
        json!({"transport_id": tr_re["transport_id"], "kind": "video", "source_kind": "screen_share"}),
    )
    .await;
    assert!(
        pr_re["producer_id"]
            .as_str()
            .is_some_and(|s| Uuid::parse_str(s).is_ok())
    );

    // 60s empty-room reaper cleans up and syncs sfu_active_rooms gauge to 0 (OBS-P3-001).
    for (idx, ws) in conns.iter_mut().enumerate().skip(2) {
        ctrl(ws, 300 + idx as u64, &rm, "LEAVE", json!({})).await;
    }
    env.clk.advance_secs(61);
    let reaped = st.call_signaling.reap_empty_sfu_rooms().await.unwrap();
    assert!(reaped.contains(&rm));
    assert_eq!(st.sfu_backend.active_room_count().unwrap(), 0);
    let (mst, mtxt) = env
        .req(Method::GET, &format!("{}/metrics", env.metrics), "", None)
        .await;
    assert!(mst == 200 && mtxt.contains("sfu_active_rooms 0"));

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
        let res = join_with_header_token(ws, 40 + idx as u64, &sr, &tok, json!({})).await;
        assert_eq!(res["room_id"], sr);
    }

    // Assert 5 (BLK-G3-P3-03c): old 1-1 P2P session is released after cutover -> new P2P call is not Busy.
    assert!(!env.gw.state.call_signaling.is_user_in_call(alice.0));
    assert!(!env.gw.state.call_signaling.is_user_in_call(bob.0));
    let cid2 = Uuid::now_v7().to_string();
    let inv2 = proto::CallInvite {
        call_id: cid2.clone(),
        conversation_id: conv_id.to_string(),
        media_kind: proto::CallMediaKind::Audio as i32,
        sdp_offer: "v=0".into(),
        ..proto::CallInvite::default()
    };
    wa.send(50, B::CallInvite(inv2)).await;
    wb.expect_call("invite", &cid2, "").await;

    let (cs, uids) = ([conv_id, fill_conv], [alice.0, bob.0, carol.0]);
    env.done(vec![wa, wb, wc], &cs, &uids).await;
}

#[tokio::test]
async fn abrupt_ws_disconnect_in_sfu_room_frees_slot_closes_udp_and_emits_peer_left_live_pg() {
    // Arrange: 3-peer SFU room with live screen_share producer & UDP SRTP forwarding
    let Some(env) = SfuLiveEnv::spawn(4).await else {
        return;
    };
    let users = env.seed(3).await;
    let (alice, bob, carol) = (&users[0], &users[1], &users[2]);
    let grp = env.conv(alice, "GROUP", &[bob.0, carol.0]).await;
    let (_, ta) = env.tok("drop-sfu", grp, alice, 300).await;
    let (_, tb) = env.tok("drop-sfu", grp, bob, 300).await;
    let (_, tc) = env.tok("drop-sfu", grp, carol, 300).await;
    let rm = ta["room_id"].as_str().unwrap().to_owned();
    let bob_tok = tb["call_join_token"].as_str().unwrap().to_owned();
    let (mut wa, mut wb, mut wc) = (env.ws(alice).await, env.ws(bob).await, env.ws(carol).await);
    join_with_header_token(
        &mut wa,
        1,
        &rm,
        ta["call_join_token"].as_str().unwrap(),
        json!({}),
    )
    .await;
    join_with_header_token(&mut wb, 2, &rm, &bob_tok, json!({})).await;
    join_with_header_token(
        &mut wc,
        3,
        &rm,
        tc["call_join_token"].as_str().unwrap(),
        json!({}),
    )
    .await;

    let (tb_send, bob_sfu, bob_udp) = bind_udp_transport(&mut wb, 10, &rm, "send").await;
    let (ta_recv, _, alice_udp) = bind_udp_transport(&mut wa, 20, &rm, "recv").await;
    let prod = ctrl(
        &mut wb,
        12,
        &rm,
        "PRODUCE",
        json!({"transport_id": tb_send, "kind": "video", "source_kind": "screen_share", "ssrc": 0x1122_3344_u32}),
    )
    .await;
    ctrl(
        &mut wa,
        22,
        &rm,
        "CONSUME",
        json!({"transport_id": ta_recv, "producer_id": prod["producer_id"]}),
    )
    .await;
    assert_eq!(
        send_recv_srtp((&bob_udp, &alice_udp), bob_sfu, 1, b"LIVE").await,
        Some(srtp_frame(1, b"LIVE"))
    );

    // Act: Bob's WS drops abruptly without sending LEAVE (2 peers remain, so 60s reaper won't fire).
    wb.close().await;

    // Assert: after grace delay, Alice gets PRODUCER_CLOSED(kind+source_kind) & PEER_LEFT, UDP stops, slot frees.
    let mut saw_closed = false;
    let mut saw_left = false;
    let bob_uid = bob.0.to_string();
    while !(saw_closed && saw_left) {
        wa.wait(|_, b| match b {
            B::SfuEvent(ev) if ev.event_type == "PRODUCER_CLOSED" && ev.peer_user_id == bob_uid => {
                let p: Value = serde_json::from_slice(&ev.json_payload).unwrap();
                assert_eq!(p["kind"], "video");
                assert_eq!(p["source_kind"], "screen_share");
                saw_closed = true;
                true
            }
            B::SfuEvent(ev) if ev.event_type == "PEER_LEFT" && ev.peer_user_id == bob_uid => {
                saw_left = true;
                true
            }
            _ => false,
        })
        .await;
    }
    assert_eq!(
        send_recv_srtp((&bob_udp, &alice_udp), bob_sfu, 2, b"DEAD").await,
        None
    );
    let rooms = env.gw.state.sfu_backend.list_rooms().await.unwrap();
    assert_eq!(
        rooms
            .iter()
            .find(|r| r.room_id == rm)
            .unwrap()
            .participant_count,
        2
    );

    // Bob can reconnect cleanly after transient network drop.
    let mut wb2 = env.ws(bob).await;
    let rejoin =
        join_with_header_token(&mut wb2, 30, &rm, &bob_tok, json!({"reconnect": true})).await;
    assert_eq!(rejoin["participant_count"], 3);

    env.done(vec![wa, wb2, wc], &[grp], &[alice.0, bob.0, carol.0])
        .await;
}
