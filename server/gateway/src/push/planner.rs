//! Pure per-device push dispatch planning for iOS (`APNs` `VoIP`/Alert) and Android (`FCM`).
//!
//! Functional Core: 0% SQL, 0% HTTP, 0% Tokio, 0% system clock access.

use uuid::Uuid;

use chat_common::config::PushDispatchConfig;
use chat_common::error::AppError;
use chat_common::security::Redacted;

use super::domain::{
    build_apns_alert_message, build_apns_voip_call_cancel, build_apns_voip_incoming_call,
    build_fcm_call_cancel, build_fcm_incoming_call, build_fcm_message_alert,
};
use super::types::{
    CallCancelPushRequest, DevicePlatform, IncomingCallPushRequest, MessageAlertPushRequest,
    PushDeviceTarget, PushTransportRequest,
};

/// Pure planning output splitting ready HTTP requests from skipped-device tallies.
#[derive(Debug, Default)]
pub struct PlannedDispatches {
    pub requests: Vec<PushTransportRequest>,
    pub skipped_no_token: usize,
    pub skipped_unconfigured: usize,
}

/// Plans all `APNs` `VoIP` and `FCM` High-Priority incoming call dispatches for `devices`.
#[must_use]
pub fn plan_incoming_call_dispatches(
    cfg: &PushDispatchConfig,
    devices: &[PushDeviceTarget],
    req: &IncomingCallPushRequest,
    now_unix_secs: i64,
) -> PlannedDispatches {
    plan_for_devices(
        devices,
        None,
        true,
        |id, tok| build_apns_voip_incoming_call(cfg, id, tok, req, now_unix_secs),
        |id, tok| build_fcm_incoming_call(cfg, id, tok, req),
    )
}

/// Plans all `APNs` `VoIP` and `FCM` call cancel / answered-elsewhere dispatches for `devices`.
#[must_use]
pub fn plan_call_cancel_dispatches(
    cfg: &PushDispatchConfig,
    devices: &[PushDeviceTarget],
    req: &CallCancelPushRequest,
    now_unix_secs: i64,
) -> PlannedDispatches {
    plan_for_devices(
        devices,
        req.exclude_device_id,
        true,
        |id, tok| build_apns_voip_call_cancel(cfg, id, tok, req, now_unix_secs),
        |id, tok| build_fcm_call_cancel(cfg, id, tok, req),
    )
}

/// Plans all `APNs` Alert and `FCM` Data message alert dispatches for `devices`.
#[must_use]
pub fn plan_message_alert_dispatches(
    cfg: &PushDispatchConfig,
    devices: &[PushDeviceTarget],
    req: &MessageAlertPushRequest,
    now_unix_secs: i64,
) -> PlannedDispatches {
    plan_for_devices(
        devices,
        None,
        false,
        |id, tok| build_apns_alert_message(cfg, id, tok, req, now_unix_secs),
        |id, tok| build_fcm_message_alert(cfg, id, tok, req),
    )
}

fn plan_for_devices<FIos, FAndroid>(
    devices: &[PushDeviceTarget],
    exclude_device_id: Option<Uuid>,
    ios_uses_voip_token: bool,
    build_ios: FIos,
    build_android: FAndroid,
) -> PlannedDispatches
where
    FIos: Fn(Uuid, &str) -> Result<PushTransportRequest, AppError>,
    FAndroid: Fn(Uuid, &str) -> Result<PushTransportRequest, AppError>,
{
    let mut plan = PlannedDispatches::default();
    for device in devices {
        if exclude_device_id == Some(device.device_id) {
            continue;
        }
        let built = match device.platform {
            DevicePlatform::Ios => {
                let raw_tok = if ios_uses_voip_token {
                    device.voip_push_token.as_ref()
                } else {
                    device.push_token.as_ref()
                };
                non_empty_token(raw_tok).map(|tok| build_ios(device.device_id, tok))
            }
            DevicePlatform::Android => non_empty_token(device.push_token.as_ref())
                .map(|tok| build_android(device.device_id, tok)),
            DevicePlatform::Windows | DevicePlatform::Macos | DevicePlatform::Linux => None,
        };
        match built {
            Some(Ok(req)) => plan.requests.push(req),
            Some(Err(_)) => plan.skipped_unconfigured = plan.skipped_unconfigured.saturating_add(1),
            None => plan.skipped_no_token = plan.skipped_no_token.saturating_add(1),
        }
    }
    plan
}

fn non_empty_token(token: Option<&Redacted<String>>) -> Option<&str> {
    token
        .map(|redacted| redacted.expose().trim())
        .filter(|s| !s.is_empty())
}
