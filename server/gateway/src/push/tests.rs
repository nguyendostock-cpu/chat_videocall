//! Unit tests for Zero-PII `APNs` `PushKit`/Alert & `FCM` High-Priority push dispatcher (`WP-15`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use serde_json::Value;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::PushDispatchConfig;
use chat_common::error::AppError;
use chat_common::security::Redacted;

use crate::circuit_breaker::{CircuitState, ExternalCircuitBreakers};

use super::dispatcher::{PushDispatcher, PushHttpTransport, ReqwestPushTransport};
use super::domain::{
    APNS_VOIP_EXPIRATION_SECS, FCM_CALL_TTL_STR, build_apns_alert_message,
    build_apns_voip_incoming_call, build_fcm_incoming_call,
};
use super::repo::InMemoryPushRepository;
use super::types::{
    CallCancelPushReason, CallCancelPushRequest, CallPushMediaKind, DevicePlatform,
    IncomingCallPushRequest, MessageAlertPushRequest, PushDeviceTarget, PushProvider,
    PushTransportRequest,
};

#[derive(Debug, Default)]
struct RecordingTransport {
    sent: Mutex<Vec<PushTransportRequest>>,
    fail_apns: Mutex<bool>,
    fail_fcm: Mutex<bool>,
}

impl RecordingTransport {
    fn set_fail_apns(&self, fail: bool) {
        *self.fail_apns.lock().unwrap() = fail;
    }

    fn take_sent(&self) -> Vec<PushTransportRequest> {
        std::mem::take(&mut *self.sent.lock().unwrap())
    }
}

#[async_trait]
impl PushHttpTransport for RecordingTransport {
    async fn send(&self, request: &PushTransportRequest) -> Result<(), AppError> {
        let should_fail = match request.provider {
            PushProvider::ApnsVoip | PushProvider::ApnsAlert => *self.fail_apns.lock().unwrap(),
            PushProvider::FcmData => *self.fail_fcm.lock().unwrap(),
        };
        if should_fail {
            let service = match request.provider {
                PushProvider::ApnsVoip | PushProvider::ApnsAlert => "push_apns",
                PushProvider::FcmData => "push_fcm",
            };
            return Err(AppError::ExternalUnavailable { service });
        }
        self.sent.lock().unwrap().push(request.clone());
        Ok(())
    }
}

fn test_push_config() -> PushDispatchConfig {
    PushDispatchConfig {
        apns_push_endpoint: Some("https://apns.test.local".to_owned()),
        apns_voip_topic: Some("com.example.chat.voip".to_owned()),
        apns_key_id: Some("KEY123".to_owned()),
        apns_team_id: Some("TEAM123".to_owned()),
        apns_bundle_id: Some("com.example.chat".to_owned()),
        apns_private_key_pem: Some(Redacted::new("SUPER_SECRET_APNS_PEM".to_owned())),
        apns_use_sandbox: false,
        fcm_push_endpoint: Some("https://fcm.test.local/v1/send".to_owned()),
        fcm_project_id: Some("chat-prod".to_owned()),
        fcm_service_account_json: Some(Redacted::new("SUPER_SECRET_FCM_SA".to_owned())),
        push_auth_bearer: Some(Redacted::new("SUPER_SECRET_BEARER_TOKEN".to_owned())),
    }
}

fn sample_incoming_req(caller: Uuid, recipient: Uuid) -> IncomingCallPushRequest {
    IncomingCallPushRequest {
        call_id: "call-001".to_owned(),
        conversation_id: Uuid::new_v4(),
        caller_user_id: caller,
        caller_display_name: "Alice Nguyen".to_owned(),
        recipient_user_id: recipient,
        media_kind: CallPushMediaKind::Video,
        created_at_ms: 1_760_000_000_000,
    }
}

fn make_dispatcher(
    repo: Arc<InMemoryPushRepository>,
    transport: Arc<RecordingTransport>,
) -> (PushDispatcher, ExternalCircuitBreakers, Arc<FixedClock>) {
    let clock = Arc::new(FixedClock::new(
        Utc.timestamp_millis_opt(1_760_000_000_000).unwrap(),
    ));
    let breakers = ExternalCircuitBreakers::with_defaults(clock.clone()).unwrap();
    let dispatcher = PushDispatcher::with_transport(
        test_push_config(),
        repo.clone(),
        repo,
        breakers.clone(),
        transport,
        clock.clone(),
    );
    (dispatcher, breakers, clock)
}

async fn register_mobile_pair(repo: &InMemoryPushRepository, user_id: Uuid) -> (Uuid, Uuid) {
    let ios_id = Uuid::new_v4();
    let android_id = Uuid::new_v4();
    repo.register_device(PushDeviceTarget {
        device_id: ios_id,
        user_id,
        platform: DevicePlatform::Ios,
        push_token: Some(Redacted::new("apns-tok".to_owned())),
        voip_push_token: Some(Redacted::new("voip-tok".to_owned())),
    })
    .await;
    repo.register_device(PushDeviceTarget {
        device_id: android_id,
        user_id,
        platform: DevicePlatform::Android,
        push_token: Some(Redacted::new("fcm-tok".to_owned())),
        voip_push_token: None,
    })
    .await;
    (ios_id, android_id)
}

#[test]
fn apns_voip_incoming_call_has_exact_headers() {
    let cfg = test_push_config();
    let req = sample_incoming_req(Uuid::new_v4(), Uuid::new_v4());
    let now_secs = 1_760_000_000_i64;
    let built = build_apns_voip_incoming_call(&cfg, Uuid::new_v4(), "voip-tok-123", &req, now_secs)
        .unwrap();
    let headers: HashMap<_, _> = built.headers.iter().cloned().collect();
    let expected_exp = (now_secs + i64::try_from(APNS_VOIP_EXPIRATION_SECS).unwrap()).to_string();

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
    let cfg = test_push_config();
    let caller = Uuid::new_v4();
    let req = sample_incoming_req(caller, Uuid::new_v4());
    let built =
        build_apns_voip_incoming_call(&cfg, Uuid::new_v4(), "voip-tok-123", &req, 1_760_000_000)
            .unwrap();
    let obj = built.body_json.as_object().unwrap();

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
    let cfg = test_push_config();
    let caller = Uuid::new_v4();
    let recipient = Uuid::new_v4();
    let req = sample_incoming_req(caller, recipient);

    let fcm = build_fcm_incoming_call(&cfg, Uuid::new_v4(), "fcm-tok-abc", &req).unwrap();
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

    let msg_req = MessageAlertPushRequest {
        conversation_id: Uuid::new_v4(),
        sender_user_id: caller,
        sender_display_name: "Alice".to_owned(),
        recipient_user_id: recipient,
        created_at_ms: 1_760_000_000_000,
    };
    let apns_alert = build_apns_alert_message(
        &cfg,
        Uuid::new_v4(),
        "apns-alert-tok",
        &msg_req,
        1_760_000_000,
    )
    .unwrap();
    let serialized = apns_alert.body_json.to_string();
    assert!(serialized.contains("push.message.new"));
    assert!(!serialized.contains("body_text"));
}

#[tokio::test]
async fn call_cancel_and_answered_elsewhere_push_excludes_winning_device() {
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
    let repo = Arc::new(InMemoryPushRepository::new());
    let transport = Arc::new(RecordingTransport::default());
    let (dispatcher, _, _) = make_dispatcher(repo.clone(), transport.clone());

    let alice = Uuid::new_v4();
    let bob = Uuid::new_v4();
    let _ = register_mobile_pair(&repo, alice).await;
    let _ = register_mobile_pair(&repo, bob).await;
    repo.add_block(bob, alice).await;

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
    assert!(r1.blocked_by_user_block && r2.blocked_by_user_block && r3.blocked_by_user_block);
    assert!(transport.take_sent().is_empty());

    // Fail-closed when block check DB query errors
    repo.set_fail_block_lookup(true).await;
    let r4 = dispatcher
        .dispatch_incoming_call(&sample_incoming_req(Uuid::new_v4(), bob))
        .await;
    assert_eq!(r4.attempted, 0);
    assert!(transport.take_sent().is_empty());
}

#[tokio::test]
async fn circuit_breaker_isolates_apns_failures_without_impacting_fcm_or_callers() {
    let repo = Arc::new(InMemoryPushRepository::new());
    let transport = Arc::new(RecordingTransport::default());
    let (dispatcher, breakers, clock) = make_dispatcher(repo.clone(), transport.clone());

    let caller = Uuid::new_v4();
    let recipient = Uuid::new_v4();
    let _ = register_mobile_pair(&repo, recipient).await;
    transport.set_fail_apns(true);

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

    let report_open = dispatcher
        .dispatch_incoming_call(&sample_incoming_req(caller, recipient))
        .await;
    assert_eq!(report_open.skipped_circuit_open, 1);
    assert_eq!(report_open.delivered, 1);

    transport.set_fail_apns(false);
    clock.advance_secs(31);
    let _ = dispatcher
        .dispatch_incoming_call(&sample_incoming_req(caller, recipient))
        .await;
    let _ = dispatcher
        .dispatch_incoming_call(&sample_incoming_req(caller, recipient))
        .await;
    assert_eq!(breakers.push_apns.state(), CircuitState::Closed);
}

#[test]
fn zero_pii_debug_redacts_tokens_urls_secrets_and_display_names() {
    let cfg = test_push_config();
    let req = sample_incoming_req(Uuid::new_v4(), Uuid::new_v4());
    let built =
        build_apns_voip_incoming_call(&cfg, Uuid::new_v4(), "SECRET_VOIP_DEVICE_TOKEN", &req, 100)
            .unwrap();
    let debug_all = format!("{built:?} {req:?} {cfg:?}");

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
    let clock = Arc::new(FixedClock::new(
        Utc.timestamp_millis_opt(1_760_000_000_000).unwrap(),
    ));
    let breakers = ExternalCircuitBreakers::with_defaults(clock).unwrap();
    assert!(ReqwestPushTransport::from_breakers(&breakers).is_ok());
}
