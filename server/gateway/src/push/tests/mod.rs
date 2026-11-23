//! Unit tests for Zero-PII `APNs` `PushKit`/Alert & `FCM` High-Priority push dispatcher (`WP-15`).

mod fixtures;

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{TimeZone, Utc};
use serde_json::Value;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::security::Redacted;

use crate::circuit_breaker::{CircuitState, ExternalCircuitBreakers};

use super::domain::{
    APNS_VOIP_EXPIRATION_SECS, FCM_CALL_TTL_STR, build_apns_alert_message,
    build_apns_voip_incoming_call, build_fcm_incoming_call,
};
use super::repo::InMemoryPushRepository;
use super::transport::ReqwestPushTransport;
use super::types::{
    CallCancelPushReason, CallCancelPushRequest, DevicePlatform, MessageAlertPushRequest,
    PushDeviceTarget, PushProvider,
};
use fixtures::{
    RecordingTransport, make_dispatcher, register_mobile_pair, sample_incoming_req,
    test_push_config,
};

#[test]
fn apns_voip_incoming_call_has_exact_headers() {
    // Arrange
    let cfg = test_push_config();
    let req = sample_incoming_req(Uuid::new_v4(), Uuid::new_v4());
    let now_secs = 1_760_000_000_i64;

    // Act
    let built = build_apns_voip_incoming_call(&cfg, Uuid::new_v4(), "voip-tok-123", &req, now_secs)
        .unwrap();
    let headers: HashMap<_, _> = built.headers.iter().cloned().collect();
    let expected_exp = (now_secs + i64::try_from(APNS_VOIP_EXPIRATION_SECS).unwrap()).to_string();

    // Assert
    assert_eq!(built.provider, PushProvider::ApnsVoip);
    assert_eq!(
        built.url.expose(),
        "https://apns.test.local/3/device/voip-tok-123"
    );
    assert_eq!(
        headers.get("apns-push-type").map(String::as_str),
        Some("voip")
    );
    assert_eq!(headers.get("apns-priority").map(String::as_str), Some("10"));
    assert_eq!(headers.get("apns-expiration"), Some(&expected_exp));
    assert_eq!(
        headers.get("apns-topic").map(String::as_str),
        Some("com.example.chat.voip")
    );
}

#[test]
fn apns_voip_incoming_call_payload_is_strictly_zero_pii() {
    // Arrange
    let cfg = test_push_config();
    let caller = Uuid::new_v4();
    let req = sample_incoming_req(caller, Uuid::new_v4());

    // Act
    let built =
        build_apns_voip_incoming_call(&cfg, Uuid::new_v4(), "voip-tok-123", &req, 1_760_000_000)
            .unwrap();
    let obj = built.body_json.as_object().unwrap();

    // Assert
    assert_eq!(obj.len(), 6);
    assert_eq!(obj.get("call_id").and_then(Value::as_str), Some("call-001"));
    assert_eq!(
        obj.get("conversation_id").and_then(Value::as_str),
        Some(req.conversation_id.to_string().as_str())
    );
    assert_eq!(
        obj.get("caller_user_id").and_then(Value::as_str),
        Some(caller.to_string().as_str())
    );
    assert_eq!(
        obj.get("caller_display_name").and_then(Value::as_str),
        Some("Alice Nguyen")
    );
    assert_eq!(obj.get("media_kind").and_then(Value::as_str), Some("VIDEO"));
    assert_eq!(
        obj.get("created_at_ms").and_then(Value::as_i64),
        Some(1_760_000_000_000)
    );
    assert!(!obj.contains_key("sdp_offer"));
    assert!(!obj.contains_key("candidate"));
    assert!(!obj.contains_key("body_text"));
}

#[test]
fn apns_alert_and_fcm_high_priority_data_payloads_have_zero_pii_and_35s_ttl() {
    // Arrange
    let cfg = test_push_config();
    let caller = Uuid::new_v4();
    let recipient = Uuid::new_v4();
    let req = sample_incoming_req(caller, recipient);
    let msg_req = MessageAlertPushRequest {
        conversation_id: Uuid::new_v4(),
        sender_user_id: caller,
        sender_display_name: "Alice".to_owned(),
        recipient_user_id: recipient,
        created_at_ms: 1_760_000_000_000,
    };

    // Act
    let fcm = build_fcm_incoming_call(&cfg, Uuid::new_v4(), "fcm-tok-abc", &req).unwrap();
    let apns_alert = build_apns_alert_message(
        &cfg,
        Uuid::new_v4(),
        "apns-alert-tok",
        &msg_req,
        1_760_000_000,
    )
    .unwrap();
    let serialized = apns_alert.body_json.to_string();

    // Assert
    assert_eq!(fcm.provider, PushProvider::FcmData);
    assert_eq!(
        fcm.body_json["message"]["android"]["priority"].as_str(),
        Some("high")
    );
    assert_eq!(
        fcm.body_json["message"]["android"]["ttl"].as_str(),
        Some(FCM_CALL_TTL_STR)
    );
    assert_eq!(
        fcm.body_json["message"]["data"]["type"].as_str(),
        Some("incoming_call")
    );
    assert!(fcm.body_json["message"]["data"].get("sdp_offer").is_none());
    assert!(serialized.contains("push.message.new"));
    assert!(!serialized.contains("body_text"));
}

#[tokio::test]
async fn call_cancel_and_answered_elsewhere_push_excludes_winning_device() {
    // Arrange
    let repo = Arc::new(InMemoryPushRepository::new());
    let transport = Arc::new(RecordingTransport::default());
    let (dispatcher, _, _) = make_dispatcher(repo.clone(), transport.clone());

    let caller = Uuid::new_v4();
    let recipient = Uuid::new_v4();
    let (ios_winning, android_tablet) = register_mobile_pair(&repo, recipient).await;
    let ios_secondary = Uuid::new_v4();
    repo.register_device(PushDeviceTarget {
        device_id: ios_secondary,
        user_id: recipient,
        platform: DevicePlatform::Ios,
        push_token: None,
        voip_push_token: Some(Redacted::new("ios-sec-voip".to_owned())),
    })
    .await;

    // Act
    let report = dispatcher
        .dispatch_call_cancel(&CallCancelPushRequest {
            call_id: "call-answered-1".to_owned(),
            conversation_id: Uuid::new_v4(),
            caller_user_id: caller,
            recipient_user_id: recipient,
            reason: CallCancelPushReason::AnsweredElsewhere {
                winning_device_id: ios_winning,
            },
            exclude_device_id: Some(ios_winning),
            created_at_ms: 1_760_000_000_500,
        })
        .await;

    // Assert
    assert!(!report.blocked_by_user_block);
    assert_eq!(report.delivered, 2);
    let sent = transport.take_sent();
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(|r| r.device_id != ios_winning));
    let ios_req = sent.iter().find(|r| r.device_id == ios_secondary).unwrap();
    assert_eq!(
        ios_req.body_json["reason"].as_str(),
        Some("answered_elsewhere")
    );
    let fcm_req = sent.iter().find(|r| r.device_id == android_tablet).unwrap();
    assert_eq!(
        fcm_req.body_json["message"]["data"]["type"].as_str(),
        Some("call_answered_elsewhere")
    );
}

#[tokio::test]
async fn user_blocks_bidirectional_blocks_all_pushkit_and_fcm_dispatches() {
    // Arrange
    let repo = Arc::new(InMemoryPushRepository::new());
    let transport = Arc::new(RecordingTransport::default());
    let (dispatcher, _, _) = make_dispatcher(repo.clone(), transport.clone());

    let alice = Uuid::new_v4();
    let bob = Uuid::new_v4();
    let _alice_pair = register_mobile_pair(&repo, alice).await;
    let _bob_pair = register_mobile_pair(&repo, bob).await;
    repo.add_block(bob, alice).await;

    // Act
    let r1 = dispatcher
        .dispatch_incoming_call(&sample_incoming_req(alice, bob))
        .await;
    let r2 = dispatcher
        .dispatch_incoming_call(&sample_incoming_req(bob, alice))
        .await;
    let r3 = dispatcher
        .dispatch_message_alert(&MessageAlertPushRequest {
            conversation_id: Uuid::new_v4(),
            sender_user_id: alice,
            sender_display_name: "Alice".to_owned(),
            recipient_user_id: bob,
            created_at_ms: 1_760_000_000_000,
        })
        .await;
    repo.set_fail_block_lookup(true).await;
    let r4 = dispatcher
        .dispatch_incoming_call(&sample_incoming_req(Uuid::new_v4(), bob))
        .await;

    // Assert
    assert!(r1.blocked_by_user_block && r2.blocked_by_user_block && r3.blocked_by_user_block);
    assert_eq!(r4.attempted, 0);
    assert!(transport.take_sent().is_empty());
}

#[tokio::test]
async fn circuit_breaker_isolates_apns_failures_without_impacting_fcm_or_callers() {
    // Arrange
    let repo = Arc::new(InMemoryPushRepository::new());
    let transport = Arc::new(RecordingTransport::default());
    let (dispatcher, breakers, clock) = make_dispatcher(repo.clone(), transport.clone());

    let caller = Uuid::new_v4();
    let recipient = Uuid::new_v4();
    let _pair = register_mobile_pair(&repo, recipient).await;
    transport.set_fail_apns(true);

    // Act & Assert 1: 5 APNs failures trip APNs breaker while FCM stays Closed
    for idx in 0..5 {
        let mut req = sample_incoming_req(caller, recipient);
        req.call_id = format!("call-trip-{idx}");
        let report = dispatcher.dispatch_incoming_call(&req).await;
        assert_eq!(
            (report.attempted, report.delivered, report.failed),
            (2, 1, 1)
        );
    }
    assert_eq!(breakers.push_apns.state(), CircuitState::Open);
    assert_eq!(breakers.push_fcm.state(), CircuitState::Closed);

    // Act & Assert 2: open breaker skips APNs, then recovers after cooldown
    let report_open = dispatcher
        .dispatch_incoming_call(&sample_incoming_req(caller, recipient))
        .await;
    assert_eq!(report_open.skipped_circuit_open, 1);
    assert_eq!(report_open.delivered, 1);

    transport.set_fail_apns(false);
    clock.advance_secs(31);
    let rec1 = dispatcher
        .dispatch_incoming_call(&sample_incoming_req(caller, recipient))
        .await;
    let rec2 = dispatcher
        .dispatch_incoming_call(&sample_incoming_req(caller, recipient))
        .await;
    assert_eq!(rec1.delivered, 2);
    assert_eq!(rec2.delivered, 2);
    assert_eq!(breakers.push_apns.state(), CircuitState::Closed);
}

#[test]
fn zero_pii_debug_redacts_tokens_urls_secrets_and_display_names() {
    // Arrange
    let cfg = test_push_config();
    let req = sample_incoming_req(Uuid::new_v4(), Uuid::new_v4());
    let built =
        build_apns_voip_incoming_call(&cfg, Uuid::new_v4(), "SECRET_VOIP_DEVICE_TOKEN", &req, 100)
            .unwrap();

    // Act
    let debug_all = format!("{built:?} {req:?} {cfg:?}");

    // Assert
    for forbidden in [
        "SECRET_VOIP_DEVICE_TOKEN",
        "SUPER_SECRET_BEARER_TOKEN",
        "SUPER_SECRET_APNS_PEM",
        "SUPER_SECRET_FCM_SA",
        "Alice Nguyen",
    ] {
        assert!(!debug_all.contains(forbidden), "leaked {forbidden}");
    }
}

#[test]
fn reqwest_transport_builds_with_circuit_breaker_timeout_ceilings() {
    // Arrange
    let clock = Arc::new(FixedClock::new(
        Utc.timestamp_millis_opt(1_760_000_000_000).unwrap(),
    ));
    let breakers = ExternalCircuitBreakers::with_defaults(clock).unwrap();

    // Act & Assert
    assert!(ReqwestPushTransport::from_breakers(&breakers).is_ok());
}
