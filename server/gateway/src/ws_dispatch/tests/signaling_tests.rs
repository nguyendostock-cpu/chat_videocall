//! Unit tests for `ws_dispatch` P2P call signaling, ringing replay, server-only guards, and SFU routing.

use std::time::Duration;

use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::{WsCommandDispatcher as _, codec};

use super::fixtures::{build_harness, make_session, register_hub_session, setup_direct_room};
use super::sfu_fixtures::{
    build_sfu_dispatch_harness, establish_p2p_call, upgrade_third_party_to_sfu,
};

#[tokio::test]
async fn dispatch_handles_p2p_call_signaling_lifecycle() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let bob_sess = make_session(bob);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);
    let call_id = Uuid::now_v7().to_string();

    // Act
    let invite = p2p_invite_payload(&call_id, conv_id);
    let ice = p2p_ice_payload(&call_id);
    let hangup = p2p_hangup_payload(&call_id);
    h.dispatcher
        .dispatch(&alice_sess, 12, invite)
        .await
        .unwrap();
    let inv_frame = bob_reg.receiver.recv().await.expect("bob CallInvite");
    h.dispatcher.dispatch(&alice_sess, 13, ice).await.unwrap();
    let ice_frame = bob_reg.receiver.recv().await.expect("bob CallIceCandidate");
    h.dispatcher
        .dispatch(&alice_sess, 14, hangup.clone())
        .await
        .unwrap();
    let hangup_frame = bob_reg.receiver.recv().await.expect("bob CallHangup");

    // Assert
    assert!(matches!(
        codec::decode_envelope(&inv_frame.bytes)
            .unwrap()
            .payload
            .body,
        Some(wire_payload::Body::CallInvite(_))
    ));
    assert!(matches!(
        codec::decode_envelope(&ice_frame.bytes)
            .unwrap()
            .payload
            .body,
        Some(wire_payload::Body::CallIceCandidate(_))
    ));
    assert!(matches!(
        codec::decode_envelope(&hangup_frame.bytes)
            .unwrap()
            .payload
            .body,
        Some(wire_payload::Body::CallHangup(_))
    ));
    let after_end = h.dispatcher.dispatch(&bob_sess, 15, hangup).await;
    assert!(matches!(after_end, Err(AppError::NotFound)));
}

fn p2p_invite_payload(call_id: &str, conv_id: Uuid) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::CallInvite(proto::CallInvite {
            call_id: call_id.to_owned(),
            conversation_id: conv_id.to_string(),
            media_kind: proto::CallMediaKind::Video as i32,
            sdp_offer: "v=0".to_owned(),
            ..proto::CallInvite::default()
        })),
    }
}

fn p2p_ice_payload(call_id: &str) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::CallIceCandidate(
            proto::CallIceCandidate {
                call_id: call_id.to_owned(),
                candidate: "candidate:1".to_owned(),
                sdp_mid: "0".to_owned(),
                sdp_mline_index: 0,
            },
        )),
    }
}

fn p2p_hangup_payload(call_id: &str) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::CallHangup(proto::CallHangup {
            call_id: call_id.to_owned(),
            reason: "NORMAL".to_owned(),
        })),
    }
}

#[tokio::test]
async fn on_connected_replays_ringing_call_invite_for_offline_and_second_callee_device() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let alice_sess = make_session(alice);
    let call_id = Uuid::now_v7().to_string();
    let offer_sdp = "v=0\r\no=- 77 1 IN IP4 127.0.0.1\r\ns=wake-offer";

    let invite = proto::WirePayload {
        body: Some(wire_payload::Body::CallInvite(proto::CallInvite {
            call_id: call_id.clone(),
            conversation_id: conv_id.to_string(),
            media_kind: proto::CallMediaKind::Audio as i32,
            sdp_offer: offer_sdp.to_owned(),
            ..proto::CallInvite::default()
        })),
    };
    h.dispatcher
        .dispatch(&alice_sess, 21, invite)
        .await
        .unwrap();

    // Act: Bob device 1 wakes up from offline and connects, then Bob device 2 connects while ringing.
    let bob_dev1 = make_session(bob);
    let mut bob_reg1 = register_hub_session(&h.hub, &bob_dev1);
    h.dispatcher.on_connected(&bob_dev1).await;

    let bob_dev2 = make_session(bob);
    let mut bob_reg2 = register_hub_session(&h.hub, &bob_dev2);
    h.dispatcher.on_connected(&bob_dev2).await;

    // Assert: both newly connected callee devices receive the replayed CallInvite with exact SDP.
    for rx in [&mut bob_reg1.receiver, &mut bob_reg2.receiver] {
        let frame = rx.try_recv().expect("replayed CallInvite on connect");
        let decoded = codec::decode_envelope(&frame.bytes).unwrap();
        assert!(matches!(
            decoded.payload.body,
            Some(wire_payload::Body::CallInvite(ref inv))
                if inv.call_id == call_id && inv.sdp_offer == offer_sdp
        ));
    }
}

#[tokio::test]
async fn dispatch_rejects_server_only_call_and_sfu_frames() {
    // Arrange
    let h = build_harness();
    let alice = make_session(Uuid::now_v7());

    // Act & Assert: every server-originated frame sent by a client is rejected cleanly
    let server_only_frames = [
        wire_payload::Body::CallUpgradeToSfu(proto::CallUpgradeToSfu {
            call_id: "c-sfu".to_owned(),
            ..proto::CallUpgradeToSfu::default()
        }),
        wire_payload::Body::SfuControlResponse(proto::SfuControlResponse::default()),
        wire_payload::Body::SfuEvent(proto::SfuEvent::default()),
        wire_payload::Body::ReconnectMedia(proto::ReconnectMedia::default()),
        wire_payload::Body::CallPeerReconnecting(proto::CallPeerReconnecting::default()),
        wire_payload::Body::CallAnsweredElsewhere(proto::CallAnsweredElsewhere {
            call_id: "c-ans".to_owned(),
            winning_device_id: Uuid::now_v7().to_string(),
        }),
        wire_payload::Body::CallBusy(proto::CallBusy {
            call_id: "c-busy".to_owned(),
        }),
        wire_payload::Body::CallTimeout(proto::CallTimeout {
            call_id: "c-to".to_owned(),
        }),
    ];
    for (idx, body) in server_only_frames.into_iter().enumerate() {
        let err = h
            .dispatcher
            .dispatch(
                &alice,
                40 + idx as u64,
                proto::WirePayload { body: Some(body) },
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, AppError::InvalidInput { ref message } if message.contains("server-originated")),
            "expected server-originated rejection, got: {err:?}"
        );
    }
}

#[tokio::test]
async fn dispatch_routes_call_invite_third_party_and_sfu_control_request() {
    // Arrange
    let (hub, dispatcher, conv_id, alice, bob, charlie) = build_sfu_dispatch_harness().await;
    let (alice_sess, bob_sess, charlie_sess) = (
        make_session(alice),
        make_session(bob),
        make_session(charlie),
    );
    let mut alice_reg = register_hub_session(&hub, &alice_sess);
    let mut bob_reg = register_hub_session(&hub, &bob_sess);
    let mut charlie_reg = register_hub_session(&hub, &charlie_sess);

    // Act: establish P2P call, invite third party, upgrade to SFU, then send SfuControlRequest JOIN
    let call_id = establish_p2p_call(
        &dispatcher,
        &alice_sess,
        &bob_sess,
        &mut alice_reg,
        &mut bob_reg,
        conv_id,
    )
    .await;
    let upgrade = upgrade_third_party_to_sfu(
        &dispatcher,
        &alice_sess,
        &charlie_sess,
        &mut alice_reg,
        &mut charlie_reg,
        call_id,
        charlie,
    )
    .await;
    let params = serde_json::to_vec(&serde_json::json!({
        "call_join_token": upgrade.call_join_token
    }))
    .unwrap();
    let join_ack = dispatcher
        .dispatch(
            &alice_sess,
            5,
            proto::WirePayload {
                body: Some(wire_payload::Body::SfuControlRequest(
                    proto::SfuControlRequest {
                        room_id: upgrade.room_id.clone(),
                        action: "JOIN".to_owned(),
                        call_join_token: upgrade.call_join_token,
                        json_params: params,
                    },
                )),
            },
        )
        .await
        .unwrap()
        .unwrap();

    // Assert
    assert_eq!(
        upgrade.sfu_signaling_endpoint,
        "wss://chat.example.com/v1/ws"
    );
    assert!(matches!(
        join_ack.body,
        Some(wire_payload::Body::SfuControlResponse(ref r)) if r.room_id == upgrade.room_id && r.action == "JOIN"
    ));
}

async fn recv_upgrade_frame(
    reg: &mut crate::ws::ConnectionRegistration,
) -> proto::CallUpgradeToSfu {
    let raw = reg.receiver.recv().await.unwrap();
    let decoded = codec::decode_envelope(&raw.bytes).unwrap();
    match decoded.payload.body {
        Some(wire_payload::Body::CallUpgradeToSfu(up)) => Some(up),
        _ => None,
    }
    .expect("expected CallUpgradeToSfu")
}

async fn dispatch_empty_join(
    dispatcher: &super::fixtures::TestDispatcher,
    sess: &crate::ws::AuthenticatedSession,
    room_id: &str,
    token: String,
) {
    let req = proto::SfuControlRequest {
        room_id: room_id.to_owned(),
        action: "JOIN".to_owned(),
        call_join_token: token,
        json_params: b"{}".to_vec(),
    };
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::SfuControlRequest(req)),
    };
    dispatcher.dispatch(sess, 10, payload).await.unwrap();
}

#[tokio::test]
async fn on_disconnected_evicts_dropped_sfu_peer_and_skips_reconnected_device() {
    let (hub, dispatcher, conv_id, alice, bob, charlie) = build_sfu_dispatch_harness().await;
    let dispatcher = dispatcher.with_disconnect_call_grace_delay(Duration::from_millis(40));
    let (a_s, b_s, c_s) = (
        make_session(alice),
        make_session(bob),
        make_session(charlie),
    );
    let mut a_reg = register_hub_session(&hub, &a_s);
    let mut b_reg = register_hub_session(&hub, &b_s);
    let mut c_reg = register_hub_session(&hub, &c_s);

    let call_id =
        establish_p2p_call(&dispatcher, &a_s, &b_s, &mut a_reg, &mut b_reg, conv_id).await;
    let a_up = upgrade_third_party_to_sfu(
        &dispatcher,
        &a_s,
        &c_s,
        &mut a_reg,
        &mut c_reg,
        call_id,
        charlie,
    )
    .await;
    let b_up = recv_upgrade_frame(&mut b_reg).await;
    let c_up = recv_upgrade_frame(&mut c_reg).await;

    dispatch_empty_join(&dispatcher, &a_s, &a_up.room_id, a_up.call_join_token).await;
    dispatch_empty_join(&dispatcher, &b_s, &a_up.room_id, b_up.call_join_token).await;
    dispatch_empty_join(&dispatcher, &c_s, &a_up.room_id, c_up.call_join_token).await;
    while a_reg.receiver.try_recv().is_some() {}

    // Act 1: Bob disconnects and reconnects before grace delay expires -> must NOT be evicted.
    hub.unregister_connection(b_reg.conn_id);
    dispatcher.on_disconnected(&b_s).await;
    let _b_reconnected = register_hub_session(&hub, &b_s);
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(a_reg.receiver.try_recv().is_none());

    // Act 2: Charlie disconnects abruptly and stays offline -> evicted & PEER_LEFT emitted.
    hub.unregister_connection(c_reg.conn_id);
    dispatcher.on_disconnected(&c_s).await;
    let frame = tokio::time::timeout(Duration::from_millis(300), a_reg.receiver.recv())
        .await
        .expect("PEER_LEFT within grace window")
        .expect("alice queue open");
    let decoded = codec::decode_envelope(&frame.bytes).unwrap();
    assert!(matches!(
        decoded.payload.body,
        Some(wire_payload::Body::SfuEvent(ref ev))
            if ev.event_type == "PEER_LEFT" && ev.peer_user_id == charlie.to_string()
    ));
}
