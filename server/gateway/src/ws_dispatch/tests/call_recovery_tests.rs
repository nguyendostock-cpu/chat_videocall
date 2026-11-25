//! Integration-style unit tests for `ws_dispatch` Wave 5 Track C active 1-1 P2P `20s` grace
//! separation, `CallPeerReconnecting` push, anti-zombie timeout, and `CallIceRestart` recovery.

use std::time::Duration;

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::{WsCommandDispatcher as _, codec};

use super::fixtures::{build_harness, make_session, register_hub_session, setup_direct_room};
use super::sfu_fixtures::establish_p2p_call;

#[tokio::test]
async fn active_p2p_disconnect_notifies_peer_and_survives_when_ice_restart_arrives_in_time() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let dispatcher = h
        .dispatcher
        .with_disconnect_call_grace_delay(Duration::from_millis(20))
        .with_active_call_disconnect_grace_delay(Duration::from_millis(120));
    let (alice_sess, bob_sess) = (make_session(alice), make_session(bob));
    let mut alice_reg = register_hub_session(&h.hub, &alice_sess);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);
    let call_id = establish_p2p_call(
        &dispatcher,
        &alice_sess,
        &bob_sess,
        &mut alice_reg,
        &mut bob_reg,
        conv_id,
    )
    .await;
    while bob_reg.receiver.try_recv().is_some() {}

    // Act 1: Alice disconnects -> Bob immediately receives CallPeerReconnecting
    h.hub.unregister_connection(alice_reg.conn_id);
    dispatcher.on_disconnected(&alice_sess).await;
    let recon_frame = tokio::time::timeout(Duration::from_millis(200), bob_reg.receiver.recv())
        .await
        .expect("CallPeerReconnecting frame")
        .expect("bob queue open");
    let recon_decoded = codec::decode_envelope(&recon_frame.bytes).unwrap();
    assert!(matches!(
        recon_decoded.payload.body,
        Some(wire_payload::Body::CallPeerReconnecting(ref m))
            if m.call_id == call_id && m.disconnected_user_id == alice.to_string()
    ));

    // Act 2: Wait past 3s SFU/ringing delay (20ms) -> call must still survive, then Alice reconnects + ICE restart
    tokio::time::sleep(Duration::from_millis(40)).await;
    let _alice_reconnected = register_hub_session(&h.hub, &alice_sess);
    dispatcher
        .dispatch(
            &alice_sess,
            90,
            proto::WirePayload {
                body: Some(wire_payload::Body::CallIceRestart(proto::CallIceRestart {
                    call_id: call_id.clone(),
                    sdp_offer: "v=0-restart-offer".to_owned(),
                    is_answer: false,
                })),
            },
        )
        .await
        .unwrap();
    let ice_frame = bob_reg
        .receiver
        .recv()
        .await
        .expect("relayed CallIceRestart");
    assert!(matches!(
        codec::decode_envelope(&ice_frame.bytes).unwrap().payload.body,
        Some(wire_payload::Body::CallIceRestart(ref m)) if m.call_id == call_id && !m.is_answer
    ));

    // Assert: wait past active grace delay (120ms) -> NO CallHangup emitted!
    tokio::time::sleep(Duration::from_millis(140)).await;
    assert!(bob_reg.receiver.try_recv().is_none());
}

#[tokio::test]
async fn active_p2p_disconnect_evicts_zombie_if_ws_reconnected_without_ice_restart() {
    // Arrange
    let h = build_harness();
    let (alice, bob, conv_id) = setup_direct_room(&h).await;
    let dispatcher = h
        .dispatcher
        .with_disconnect_call_grace_delay(Duration::from_millis(10))
        .with_active_call_disconnect_grace_delay(Duration::from_millis(60));
    let (alice_sess, bob_sess) = (make_session(alice), make_session(bob));
    let mut alice_reg = register_hub_session(&h.hub, &alice_sess);
    let mut bob_reg = register_hub_session(&h.hub, &bob_sess);
    let call_id = establish_p2p_call(
        &dispatcher,
        &alice_sess,
        &bob_sess,
        &mut alice_reg,
        &mut bob_reg,
        conv_id,
    )
    .await;
    while bob_reg.receiver.try_recv().is_some() {}

    // Act: Alice disconnects and reconnects WS ONLY (no CallIceRestart!)
    h.hub.unregister_connection(alice_reg.conn_id);
    dispatcher.on_disconnected(&alice_sess).await;
    let _recon = bob_reg.receiver.recv().await.expect("CallPeerReconnecting");
    let _alice_reconnected = register_hub_session(&h.hub, &alice_sess);

    // Assert: after active grace expires, Bob receives CallHangup("PEER_DISCONNECTED")
    let hangup_frame = tokio::time::timeout(Duration::from_millis(300), bob_reg.receiver.recv())
        .await
        .expect("CallHangup after zombie grace timeout")
        .expect("bob queue open");
    let decoded = codec::decode_envelope(&hangup_frame.bytes).unwrap();
    assert!(matches!(
        decoded.payload.body,
        Some(wire_payload::Body::CallHangup(ref hu))
            if hu.call_id == call_id && hu.reason == "PEER_DISCONNECTED"
    ));
}
