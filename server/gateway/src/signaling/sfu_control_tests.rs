//! Deterministic unit tests for `SfuControlRequest`, `< 3s` `kick_participant`,
//! `ReconnectMedia`, and Zero-PII SFU redaction (`US-025`, `WP-24`).

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use uuid::Uuid;

use chat_common::error::ErrorCode;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::broker::{
    BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _, SessionRevokedSignal,
};

use crate::ws::AuthenticatedSession;

use super::redacted::RedactedSignalSummary;
use super::sfu_types::{MAX_SFU_JSON_PARAMS_BYTES, ValidatedSfuControl};
use super::sfu_upgrade_tests::{
    SfuHarness, new_sfu_harness, session_for, upgrade_to_sfu_and_collect_tokens,
};

#[tokio::test]
async fn sfu_control_validates_token_binding_and_relays_events() {
    let h = new_sfu_harness(1_760_000_000_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(10), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(11), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(12), Uuid::new_v4());
    let mut tokens =
        upgrade_to_sfu_and_collect_tokens(&h, "call-ctrl-1", conv, &alice, &bob, &charlie).await;
    let (room_id, alice_tok) = tokens.remove(&alice.user_id).unwrap();
    let (_r_bob, bob_tok) = tokens.remove(&bob.user_id).unwrap();

    let stolen_err = h
        .manager
        .handle_signal(
            &alice,
            wire_payload::Body::SfuControlRequest(proto::SfuControlRequest {
                room_id: room_id.clone(),
                action: "JOIN".to_owned(),
                call_join_token: bob_tok,
                json_params: Vec::new(),
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(stolen_err.error_code(), ErrorCode::Forbidden);

    let pre_join_err = h
        .manager
        .handle_signal(
            &alice,
            wire_payload::Body::SfuControlRequest(proto::SfuControlRequest {
                room_id: room_id.clone(),
                action: "CREATE_TRANSPORT".to_owned(),
                call_join_token: String::new(),
                json_params: Vec::new(),
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(pre_join_err.error_code(), ErrorCode::Forbidden);

    let join_resp = h
        .manager
        .handle_signal(
            &alice,
            wire_payload::Body::SfuControlRequest(proto::SfuControlRequest {
                room_id: room_id.clone(),
                action: "JOIN".to_owned(),
                call_join_token: alice_tok,
                json_params: b"{}".to_vec(),
            }),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        join_resp.body,
        Some(wire_payload::Body::SfuControlResponse(ref r))
            if r.action == "JOIN" && r.room_id == room_id
    ));
}

async fn join_sfu_peers(h: &SfuHarness, room_id: &str, peers: &[(&AuthenticatedSession, &str)]) {
    for &(sess, tok) in peers {
        h.manager
            .handle_signal(
                sess,
                wire_payload::Body::SfuControlRequest(proto::SfuControlRequest {
                    room_id: room_id.to_owned(),
                    action: "JOIN".to_owned(),
                    call_join_token: tok.to_owned(),
                    json_params: b"{}".to_vec(),
                }),
            )
            .await
            .unwrap();
    }
    let _ = h.ws.take();
}

#[tokio::test]
async fn sfu_kick_participant_blocks_reconnect_and_reconnect_media_broadcasts() {
    let h = new_sfu_harness(1_760_000_000_000);
    let conv = Uuid::new_v4();
    let alice = session_for(Uuid::from_u128(10), Uuid::new_v4());
    let bob = session_for(Uuid::from_u128(11), Uuid::new_v4());
    let charlie = session_for(Uuid::from_u128(12), Uuid::new_v4());
    let mut tokens =
        upgrade_to_sfu_and_collect_tokens(&h, "call-kick-1", conv, &alice, &bob, &charlie).await;
    let (room_id, alice_tok) = tokens.remove(&alice.user_id).unwrap();
    let (_r_bob, bob_tok) = tokens.remove(&bob.user_id).unwrap();
    join_sfu_peers(&h, &room_id, &[(&alice, &alice_tok), (&bob, &bob_tok)]).await;

    assert_eq!(
        h.manager
            .broadcast_reconnect_media(&room_id, "SFU_WORKER_RESTART", 2_500),
        2
    );
    let reconn_frames = h.ws.take();
    assert!(reconn_frames.iter().all(|f| matches!(
        &f.payload.body,
        Some(wire_payload::Body::ReconnectMedia(r))
            if r.room_id == room_id && r.reason == "SFU_WORKER_RESTART" && r.jitter_ms <= 2_500
    )));

    let kicked_sent = h
        .manager
        .kick_participant_from_conversation(conv, bob.user_id)
        .await
        .unwrap();
    assert!(kicked_sent >= 2);
    let kick_frames = h.ws.take();
    assert!(kick_frames.iter().any(|f| matches!(
        &f.payload.body,
        Some(wire_payload::Body::SfuEvent(e))
            if e.event_type == "PEER_KICKED" && e.peer_user_id == bob.user_id.to_string()
    )));
    let rejoin_err = h
        .manager
        .handle_signal(
            &bob,
            wire_payload::Body::SfuControlRequest(proto::SfuControlRequest {
                room_id,
                action: "JOIN".to_owned(),
                call_join_token: bob_tok,
                json_params: Vec::new(),
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(rejoin_err.error_code(), ErrorCode::Forbidden);
}

#[test]
fn sfu_redacted_summary_and_validated_control_mask_tokens_and_params() {
    let secret_token = "ed25519.SECRET_JOIN_TOKEN_DO_NOT_LOG";
    let secret_dtls = br#"{"dtlsParameters":{"fingerprint":"SECRET_DTLS_FP"}}"#;
    let raw_req = proto::SfuControlRequest {
        room_id: "room-z".to_owned(),
        action: "JOIN".to_owned(),
        call_join_token: secret_token.to_owned(),
        json_params: secret_dtls.to_vec(),
    };
    let wire_req = wire_payload::Body::SfuControlRequest(raw_req.clone());
    let wire_up = wire_payload::Body::CallUpgradeToSfu(proto::CallUpgradeToSfu {
        call_id: "c-1".to_owned(),
        room_id: "room-z".to_owned(),
        sfu_signaling_endpoint: "wss://chat.example.com/v1/ws".to_owned(),
        call_join_token: secret_token.to_owned(),
        participant_user_ids: vec![Uuid::new_v4().to_string()],
    });

    let parsed = ValidatedSfuControl::parse(raw_req).unwrap();
    let dbg = format!(
        "{parsed:?} {:?} {:?}",
        RedactedSignalSummary(&wire_req),
        RedactedSignalSummary(&wire_up)
    );

    assert!(!dbg.contains("SECRET_JOIN_TOKEN_DO_NOT_LOG"));
    assert!(!dbg.contains("SECRET_DTLS_FP"));
    assert!(dbg.contains("[REDACTED]"));
}

#[test]
fn validated_sfu_control_rejects_json_params_over_16kib() {
    let at_cap = proto::SfuControlRequest {
        room_id: "room-cap".to_owned(),
        action: "CREATE_TRANSPORT".to_owned(),
        call_join_token: String::new(),
        json_params: vec![b' '; MAX_SFU_JSON_PARAMS_BYTES],
    };
    assert!(ValidatedSfuControl::parse(at_cap).is_ok());

    let over_cap = proto::SfuControlRequest {
        room_id: "room-cap".to_owned(),
        action: "CREATE_TRANSPORT".to_owned(),
        call_join_token: String::new(),
        json_params: vec![b' '; MAX_SFU_JSON_PARAMS_BYTES + 1],
    };
    let err = ValidatedSfuControl::parse(over_cap).unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::InvalidInput);
}

#[test]
fn validated_sfu_control_join_injects_token_preserves_fields_and_enforces_16kib_cap() {
    let tok = "ed25519.JOIN_TOKEN_SECRET_VALUE";
    for raw_params in [
        Vec::new(),
        b"{}".to_vec(),
        br#"{"device_id":"dev-1","reconnect":true}"#.to_vec(),
        br#"{"call_join_token":""}"#.to_vec(),
    ] {
        let parsed = ValidatedSfuControl::parse(proto::SfuControlRequest {
            room_id: "room-join-norm".to_owned(),
            action: "JOIN".to_owned(),
            call_join_token: tok.to_owned(),
            json_params: raw_params,
        })
        .expect("normalized JOIN params");
        let val: serde_json::Value = serde_json::from_slice(&parsed.json_params).unwrap();
        assert_eq!(val["call_join_token"], tok);
        assert!(!format!("{parsed:?}").contains("JOIN_TOKEN_SECRET_VALUE"));
    }

    let reconnect = ValidatedSfuControl::parse(proto::SfuControlRequest {
        room_id: "room-join-norm".to_owned(),
        action: "JOIN".to_owned(),
        call_join_token: tok.to_owned(),
        json_params: br#"{"device_id":"dev-1","reconnect":true}"#.to_vec(),
    })
    .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&reconnect.json_params).unwrap();
    assert_eq!(v["device_id"], "dev-1");
    assert_eq!(v["reconnect"], true);

    let bad_array = ValidatedSfuControl::parse(proto::SfuControlRequest {
        room_id: "room-join-norm".to_owned(),
        action: "JOIN".to_owned(),
        call_join_token: tok.to_owned(),
        json_params: b"[1,2,3]".to_vec(),
    })
    .unwrap_err();
    assert_eq!(bad_array.error_code(), ErrorCode::InvalidInput);

    let near_cap = serde_json::to_vec(&serde_json::json!({
        "pad": "a".repeat(MAX_SFU_JSON_PARAMS_BYTES - 24)
    }))
    .unwrap();
    assert!(near_cap.len() <= MAX_SFU_JSON_PARAMS_BYTES);
    let over_after_inject = ValidatedSfuControl::parse(proto::SfuControlRequest {
        room_id: "room-join-norm".to_owned(),
        action: "JOIN".to_owned(),
        call_join_token: tok.to_owned(),
        json_params: near_cap,
    })
    .unwrap_err();
    assert_eq!(over_after_inject.error_code(), ErrorCode::InvalidInput);
}

#[tokio::test]
async fn sfu_broker_session_revocation_evicts_device_and_post_reap_blocks_replay() {
    let h = new_sfu_harness(1_760_000_000_000);
    let conv = Uuid::new_v4();
    let (a, b, c) = (
        session_for(Uuid::from_u128(20), Uuid::new_v4()),
        session_for(Uuid::from_u128(21), Uuid::new_v4()),
        session_for(Uuid::from_u128(22), Uuid::new_v4()),
    );
    let mut toks = upgrade_to_sfu_and_collect_tokens(&h, "call-sec-evict", conv, &a, &b, &c).await;
    let (room_id, a_tok) = toks.remove(&a.user_id).unwrap();
    let (_, b_tok) = toks.remove(&b.user_id).unwrap();
    let (_, c_tok) = toks.remove(&c.user_id).unwrap();
    join_sfu_peers(&h, &room_id, &[(&a, &a_tok), (&b, &b_tok), (&c, &c_tok)]).await;

    let broker = Arc::new(InProcessBroker::new(32));
    let sub = broker
        .subscribe(BrokerTopic::SessionRevocations)
        .await
        .unwrap();
    let (drain_tx, drain_rx) = watch::channel(false);
    let manager = Arc::new(h.manager);
    let listener = manager.spawn_session_revocation_listener(sub, drain_rx);
    let sig = SessionRevokedSignal {
        user_id: c.user_id,
        device_id: c.device_id,
        revoked_session_ver: 2,
        reason: "LOGOUT".to_owned(),
    };
    broker
        .publish(
            BrokerTopic::SessionRevocations,
            BrokerEvent::SessionRevoked(sig),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(h.backend.evicted_devices(), vec![(c.user_id, c.device_id)]);

    manager
        .kick_participant_from_conversation(conv, b.user_id)
        .await
        .unwrap();
    h.clock.advance_secs(61);
    assert!(
        manager
            .reap_empty_sfu_rooms()
            .await
            .unwrap()
            .contains(&room_id)
    );
    let req = proto::SfuControlRequest {
        room_id,
        action: "JOIN".to_owned(),
        call_join_token: b_tok,
        json_params: b"{}".to_vec(),
    };
    let err = manager
        .handle_signal(&b, wire_payload::Body::SfuControlRequest(req))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), ErrorCode::Forbidden);
    let _ = drain_tx.send(true);
    let _ = listener.await;
}
