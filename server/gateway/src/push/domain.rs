//! Pure Zero-PII payload and endpoint builders for `APNs` `PushKit`/Alert and `FCM` High-Priority
//! Data notifications (`WP-15`, `US-021`, `US-022`).
//!
//! Functional Core: 0% SQL, 0% HTTP, 0% Tokio, 0% system clock access.

use serde_json::{Value, json};
use uuid::Uuid;

use chat_common::config::PushDispatchConfig;
use chat_common::error::AppError;
use chat_common::security::Redacted;

use super::types::{
    CallCancelPushReason, CallCancelPushRequest, IncomingCallPushRequest, MessageAlertPushRequest,
    PushProvider, PushTransportRequest,
};

/// `APNs` `VoIP` `PushKit` expiration window in seconds (`30..=35s` per `US-021`).
pub const APNS_VOIP_EXPIRATION_SECS: u64 = 35;
/// `APNs` standard message alert expiration window in seconds (1 hour).
pub const APNS_ALERT_EXPIRATION_SECS: u64 = 3_600;
/// `FCM` High-Priority Data TTL string for incoming call / cancel notifications (`US-022`).
pub const FCM_CALL_TTL_STR: &str = "35s";
/// `FCM` Data TTL string for offline message alerts.
pub const FCM_ALERT_TTL_STR: &str = "3600s";
/// Apple production `APNs` HTTP/2 base URL.
pub const APNS_PROD_HOST: &str = "https://api.push.apple.com";
/// Apple sandbox `APNs` HTTP/2 base URL.
pub const APNS_SANDBOX_HOST: &str = "https://api.sandbox.push.apple.com";
/// Firebase Cloud Messaging HTTP v1 base URL.
pub const FCM_V1_BASE: &str = "https://fcm.googleapis.com/v1/projects";

/// Resolves the `APNs` base URL using an explicit override or Apple prod/sandbox host.
#[must_use]
pub fn resolve_apns_base_url(cfg: &PushDispatchConfig) -> String {
    if let Some(custom) = cfg.apns_push_endpoint.as_deref() {
        return custom.trim_end_matches('/').to_owned();
    }
    if cfg.apns_use_sandbox {
        APNS_SANDBOX_HOST.to_owned()
    } else {
        APNS_PROD_HOST.to_owned()
    }
}

/// Resolves the `APNs` `VoIP` `PushKit` topic (`APNS_VOIP_TOPIC` or `<bundle_id>.voip`).
#[must_use]
pub fn resolve_apns_voip_topic(cfg: &PushDispatchConfig) -> Option<String> {
    if let Some(topic) = cfg.apns_voip_topic.as_deref()
        && !topic.trim().is_empty()
    {
        return Some(topic.trim().to_owned());
    }
    cfg.apns_bundle_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| format!("{id}.voip"))
}

/// Resolves the `FCM` HTTP v1 endpoint URL (`FCM_PUSH_ENDPOINT` or project-scoped Google URL).
#[must_use]
pub fn resolve_fcm_url(cfg: &PushDispatchConfig) -> Option<String> {
    if let Some(custom) = cfg.fcm_push_endpoint.as_deref()
        && !custom.trim().is_empty()
    {
        return Some(custom.trim().to_owned());
    }
    cfg.fcm_project_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| format!("{FCM_V1_BASE}/{id}/messages:send"))
}

/// Builds a Zero-PII `APNs` `VoIP` `PushKit` incoming call request (`apns-push-type: voip`,
/// `apns-priority: 10`, `apns-expiration: now + 35s`).
///
/// Payload contains strictly: `call_id`, `conversation_id`, `caller_user_id`,
/// `caller_display_name`, `media_kind`, `created_at_ms` — never SDP, ICE, or message bodies.
pub fn build_apns_voip_incoming_call(
    cfg: &PushDispatchConfig,
    device_id: Uuid,
    voip_token: &str,
    req: &IncomingCallPushRequest,
    now_unix_secs: i64,
) -> Result<PushTransportRequest, AppError> {
    req.validate()?;
    let topic = resolve_apns_voip_topic(cfg).ok_or_else(|| AppError::InvalidInput {
        message: "APNs VoIP topic or bundle ID not configured".to_owned(),
    })?;
    let body = json!({
        "call_id": req.call_id,
        "conversation_id": req.conversation_id.to_string(),
        "caller_user_id": req.caller_user_id.to_string(),
        "caller_display_name": req.sanitized_caller_display_name(),
        "media_kind": req.media_kind.as_str(),
        "created_at_ms": req.created_at_ms,
    });
    build_apns_request(
        cfg,
        ApnsRequestSpec {
            provider: PushProvider::ApnsVoip,
            device_id,
            token: voip_token,
            push_type: "voip",
            topic,
            collapse_id: Some(&req.call_id),
            expiration: compute_expiration(now_unix_secs, APNS_VOIP_EXPIRATION_SECS),
            body_json: body,
        },
    )
}

/// Builds a Zero-PII `APNs` `VoIP` cancel / answered-elsewhere notification (`US-017`, `US-021`).
pub fn build_apns_voip_call_cancel(
    cfg: &PushDispatchConfig,
    device_id: Uuid,
    voip_token: &str,
    req: &CallCancelPushRequest,
    now_unix_secs: i64,
) -> Result<PushTransportRequest, AppError> {
    req.validate()?;
    let topic = resolve_apns_voip_topic(cfg).ok_or_else(|| AppError::InvalidInput {
        message: "APNs VoIP topic or bundle ID not configured".to_owned(),
    })?;
    let mut body = serde_json::Map::new();
    body.insert("call_id".to_owned(), json!(req.call_id));
    body.insert(
        "conversation_id".to_owned(),
        json!(req.conversation_id.to_string()),
    );
    body.insert("reason".to_owned(), json!(req.reason.as_str()));
    body.insert("created_at_ms".to_owned(), json!(req.created_at_ms));
    if let Some(winning_device_id) = req.reason.winning_device_id() {
        body.insert(
            "winning_device_id".to_owned(),
            json!(winning_device_id.to_string()),
        );
    }
    build_apns_request(
        cfg,
        ApnsRequestSpec {
            provider: PushProvider::ApnsVoip,
            device_id,
            token: voip_token,
            push_type: "voip",
            topic,
            collapse_id: Some(&req.call_id),
            expiration: compute_expiration(now_unix_secs, APNS_VOIP_EXPIRATION_SECS),
            body_json: Value::Object(body),
        },
    )
}

/// Builds a Zero-PII `APNs` standard Alert notification for offline chat messages (no body text).
pub fn build_apns_alert_message(
    cfg: &PushDispatchConfig,
    device_id: Uuid,
    push_token: &str,
    req: &MessageAlertPushRequest,
    now_unix_secs: i64,
) -> Result<PushTransportRequest, AppError> {
    req.validate()?;
    let topic = cfg
        .apns_bundle_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| AppError::InvalidInput {
            message: "APNs bundle ID not configured".to_owned(),
        })?
        .to_owned();
    let body = json!({
        "aps": {
            "alert": {
                "title": req.sanitized_sender_display_name(),
                "loc-key": "push.message.new"
            },
            "sound": "default"
        },
        "conversation_id": req.conversation_id.to_string(),
        "sender_user_id": req.sender_user_id.to_string(),
        "created_at_ms": req.created_at_ms,
    });
    build_apns_request(
        cfg,
        ApnsRequestSpec {
            provider: PushProvider::ApnsAlert,
            device_id,
            token: push_token,
            push_type: "alert",
            topic,
            collapse_id: None,
            expiration: compute_expiration(now_unix_secs, APNS_ALERT_EXPIRATION_SECS),
            body_json: body,
        },
    )
}

/// Builds a Zero-PII `FCM` High-Priority Data message (`priority: "high"`, `ttl: "35s"`)
/// for incoming 1-1 calls on Android 14+ (`US-022`).
pub fn build_fcm_incoming_call(
    cfg: &PushDispatchConfig,
    device_id: Uuid,
    fcm_token: &str,
    req: &IncomingCallPushRequest,
) -> Result<PushTransportRequest, AppError> {
    req.validate()?;
    let data = json!({
        "type": "incoming_call",
        "call_id": req.call_id,
        "conversation_id": req.conversation_id.to_string(),
        "caller_user_id": req.caller_user_id.to_string(),
        "caller_display_name": req.sanitized_caller_display_name(),
        "media_kind": req.media_kind.as_str(),
        "created_at_ms": req.created_at_ms.to_string(),
    });
    build_fcm_request(cfg, device_id, fcm_token, FCM_CALL_TTL_STR, &data)
}

/// Builds a Zero-PII `FCM` High-Priority Data cancel / answered-elsewhere message (`US-017`, `US-022`).
pub fn build_fcm_call_cancel(
    cfg: &PushDispatchConfig,
    device_id: Uuid,
    fcm_token: &str,
    req: &CallCancelPushRequest,
) -> Result<PushTransportRequest, AppError> {
    req.validate()?;
    let event_type = match req.reason {
        CallCancelPushReason::AnsweredElsewhere { .. } => "call_answered_elsewhere",
        CallCancelPushReason::Canceled
        | CallCancelPushReason::Timeout
        | CallCancelPushReason::Rejected
        | CallCancelPushReason::Hangup => "call_cancel",
    };
    let mut data = serde_json::Map::new();
    data.insert("type".to_owned(), json!(event_type));
    data.insert("call_id".to_owned(), json!(req.call_id));
    data.insert(
        "conversation_id".to_owned(),
        json!(req.conversation_id.to_string()),
    );
    data.insert("reason".to_owned(), json!(req.reason.as_str()));
    data.insert(
        "created_at_ms".to_owned(),
        json!(req.created_at_ms.to_string()),
    );
    if let Some(winning_device_id) = req.reason.winning_device_id() {
        data.insert(
            "winning_device_id".to_owned(),
            json!(winning_device_id.to_string()),
        );
    }
    build_fcm_request(
        cfg,
        device_id,
        fcm_token,
        FCM_CALL_TTL_STR,
        &Value::Object(data),
    )
}

/// Builds a Zero-PII `FCM` High-Priority Data message for offline chat alerts (no body text).
pub fn build_fcm_message_alert(
    cfg: &PushDispatchConfig,
    device_id: Uuid,
    fcm_token: &str,
    req: &MessageAlertPushRequest,
) -> Result<PushTransportRequest, AppError> {
    req.validate()?;
    let data = json!({
        "type": "new_message",
        "conversation_id": req.conversation_id.to_string(),
        "sender_user_id": req.sender_user_id.to_string(),
        "sender_display_name": req.sanitized_sender_display_name(),
        "created_at_ms": req.created_at_ms.to_string(),
    });
    build_fcm_request(cfg, device_id, fcm_token, FCM_ALERT_TTL_STR, &data)
}

struct ApnsRequestSpec<'a> {
    provider: PushProvider,
    device_id: Uuid,
    token: &'a str,
    push_type: &'static str,
    topic: String,
    collapse_id: Option<&'a str>,
    expiration: i64,
    body_json: Value,
}

fn build_apns_request(
    cfg: &PushDispatchConfig,
    spec: ApnsRequestSpec<'_>,
) -> Result<PushTransportRequest, AppError> {
    let token = validate_device_token(spec.token)?;
    let url = format!("{}/3/device/{token}", resolve_apns_base_url(cfg));
    let mut headers = vec![
        ("apns-push-type".to_owned(), spec.push_type.to_owned()),
        ("apns-priority".to_owned(), "10".to_owned()),
        ("apns-expiration".to_owned(), spec.expiration.to_string()),
        ("apns-topic".to_owned(), spec.topic),
    ];
    if let Some(collapse) = spec.collapse_id {
        headers.push(("apns-collapse-id".to_owned(), collapse.to_owned()));
    }
    Ok(PushTransportRequest {
        provider: spec.provider,
        device_id: spec.device_id,
        url: Redacted::new(url),
        headers,
        auth_bearer: cfg.push_auth_bearer.clone(),
        body_json: spec.body_json,
    })
}

fn build_fcm_request(
    cfg: &PushDispatchConfig,
    device_id: Uuid,
    fcm_token: &str,
    ttl: &str,
    data: &Value,
) -> Result<PushTransportRequest, AppError> {
    let token = validate_device_token(fcm_token)?;
    let url = resolve_fcm_url(cfg).ok_or_else(|| AppError::InvalidInput {
        message: "FCM endpoint or project ID not configured".to_owned(),
    })?;
    let body_json = json!({
        "message": {
            "token": token,
            "android": {
                "priority": "high",
                "ttl": ttl,
            },
            "data": data,
        }
    });
    Ok(PushTransportRequest {
        provider: PushProvider::FcmData,
        device_id,
        url: Redacted::new(url),
        headers: Vec::new(),
        auth_bearer: cfg.push_auth_bearer.clone(),
        body_json,
    })
}

fn validate_device_token(raw: &str) -> Result<&str, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 4_096 {
        return Err(AppError::InvalidInput {
            message: "push device token must be 1..=4096 bytes".to_owned(),
        });
    }
    Ok(trimmed)
}

fn compute_expiration(now_unix_secs: i64, ttl_secs: u64) -> i64 {
    let ttl_i64 = i64::try_from(ttl_secs).unwrap_or(i64::MAX);
    now_unix_secs.max(0).saturating_add(ttl_i64)
}
