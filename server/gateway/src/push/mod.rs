//! Zero-PII `APNs` `PushKit`/Alert and `FCM` High-Priority push dispatcher with bidirectional
//! `user_blocks` enforcement (`US-006` AC#1) and `ExternalCircuitBreakers` fault isolation
//! (`WP-15`, `US-021`, `US-022`).

mod dispatcher;
mod domain;
mod planner;
mod repo;
mod transport;
mod types;

pub use dispatcher::PushDispatcher;
pub use domain::{
    APNS_ALERT_EXPIRATION_SECS, APNS_PROD_HOST, APNS_SANDBOX_HOST, APNS_VOIP_EXPIRATION_SECS,
    FCM_ALERT_TTL_STR, FCM_CALL_TTL_STR, FCM_V1_BASE, build_apns_alert_message,
    build_apns_voip_call_cancel, build_apns_voip_incoming_call, build_fcm_call_cancel,
    build_fcm_incoming_call, build_fcm_message_alert, resolve_apns_base_url,
    resolve_apns_voip_topic, resolve_fcm_url,
};
pub use planner::{
    PlannedDispatches, plan_call_cancel_dispatches, plan_incoming_call_dispatches,
    plan_message_alert_dispatches,
};
pub use repo::{
    BlockCheckPort, InMemoryPushRepository, PgPushRepository, PushTargetLookup,
    SQL_GET_USER_DISPLAY_NAME, SQL_IS_BLOCKED_EITHER_WAY, SQL_LIST_ACTIVE_PUSH_DEVICES,
    UserBlockCheckerAdapter,
};
pub use transport::{PushHttpTransport, ReqwestPushTransport};
pub use types::{
    CallCancelPushReason, CallCancelPushRequest, CallPushMediaKind, DevicePlatform,
    IncomingCallPushRequest, MAX_CALLER_DISPLAY_NAME_CHARS, MessageAlertPushRequest,
    PushDeviceTarget, PushDispatchReport, PushProvider, PushTransportRequest,
};

#[cfg(test)]
mod tests;
