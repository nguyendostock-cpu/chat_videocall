//! Recording push transport and test fixture builders for `push` unit tests.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::PushDispatchConfig;
use chat_common::error::AppError;
use chat_common::security::Redacted;

use crate::circuit_breaker::ExternalCircuitBreakers;

use super::super::dispatcher::PushDispatcher;
use super::super::repo::InMemoryPushRepository;
use super::super::transport::PushHttpTransport;
use super::super::types::{
    CallPushMediaKind, DevicePlatform, IncomingCallPushRequest, PushDeviceTarget, PushProvider,
    PushTransportRequest,
};

#[derive(Debug, Default)]
pub(super) struct RecordingTransport {
    sent: Mutex<Vec<PushTransportRequest>>,
    fail_apns: Mutex<bool>,
    fail_fcm: Mutex<bool>,
}

impl RecordingTransport {
    pub(super) fn set_fail_apns(&self, fail: bool) {
        *self.fail_apns.lock().unwrap() = fail;
    }

    pub(super) fn take_sent(&self) -> Vec<PushTransportRequest> {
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

pub(super) fn test_push_config() -> PushDispatchConfig {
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

pub(super) fn sample_incoming_req(caller: Uuid, recipient: Uuid) -> IncomingCallPushRequest {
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

pub(super) fn make_dispatcher(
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

pub(super) async fn register_mobile_pair(
    repo: &InMemoryPushRepository,
    user_id: Uuid,
) -> (Uuid, Uuid) {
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
