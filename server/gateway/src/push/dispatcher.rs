//! Imperative shell dispatching Zero-PII `APNs` `PushKit`/Alert and `FCM` High-Priority Data
//! notifications through [`ExternalCircuitBreakers`] (`push_apns`, `push_fcm`) (`WP-15`).

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use metrics::counter;
use tracing::{debug, warn};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::config::PushDispatchConfig;
use chat_common::error::{AppError, ErrorCode};

use crate::circuit_breaker::{CircuitBreaker, ExternalCircuitBreakers};

use super::planner::{
    PlannedDispatches, plan_call_cancel_dispatches, plan_incoming_call_dispatches,
    plan_message_alert_dispatches,
};
use super::repo::{BlockCheckPort, PushTargetLookup};
use super::types::{
    CallCancelPushRequest, IncomingCallPushRequest, MessageAlertPushRequest, PushDispatchReport,
    PushProvider, PushTransportRequest,
};

/// HTTP transport boundary for `APNs` / `FCM` calls (mockable in unit tests without network).
#[async_trait]
pub trait PushHttpTransport: Send + Sync + fmt::Debug {
    /// Sends one prepared Zero-PII push request over HTTP/2.
    async fn send(&self, request: &PushTransportRequest) -> Result<(), AppError>;
}

/// Production `reqwest` HTTP/2 transport configured strictly from [`ExternalCircuitBreakers`]
/// (`connect_timeout <= 5s`, `read_timeout <= 10s`).
pub struct ReqwestPushTransport {
    apns_client: reqwest::Client,
    fcm_client: reqwest::Client,
}

impl fmt::Debug for ReqwestPushTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReqwestPushTransport")
            .finish_non_exhaustive()
    }
}

impl ReqwestPushTransport {
    /// Builds dedicated APNs and FCM HTTP clients inheriting explicit circuit-breaker timeouts.
    pub fn from_breakers(breakers: &ExternalCircuitBreakers) -> Result<Self, AppError> {
        let apns_client = breakers.push_apns.config().build_http_client()?;
        let fcm_client = breakers.push_fcm.config().build_http_client()?;
        Ok(Self {
            apns_client,
            fcm_client,
        })
    }
}

#[async_trait]
impl PushHttpTransport for ReqwestPushTransport {
    async fn send(&self, request: &PushTransportRequest) -> Result<(), AppError> {
        let (client, service) = match request.provider {
            PushProvider::ApnsVoip | PushProvider::ApnsAlert => (&self.apns_client, "push_apns"),
            PushProvider::FcmData => (&self.fcm_client, "push_fcm"),
        };

        let mut builder = client.post(request.url.expose()).json(&request.body_json);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        if let Some(bearer) = request.auth_bearer.as_ref() {
            builder = builder.bearer_auth(bearer.expose());
        }

        let response = builder
            .send()
            .await
            .map_err(|_| AppError::ExternalUnavailable { service })?;
        if !response.status().is_success() {
            return Err(AppError::ExternalUnavailable { service });
        }
        Ok(())
    }
}

/// Zero-PII Push Dispatcher with bidirectional `user_blocks` gating and circuit-breaker isolation.
///
/// Failures in APNs/FCM delivery or open circuit breakers are recorded in [`PushDispatchReport`]
/// and metrics; they never fail or block live WebSocket chat/signaling paths.
pub struct PushDispatcher {
    config: PushDispatchConfig,
    targets: Arc<dyn PushTargetLookup>,
    blocks: Arc<dyn BlockCheckPort>,
    breakers: ExternalCircuitBreakers,
    transport: Arc<dyn PushHttpTransport>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for PushDispatcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PushDispatcher")
            .field("config", &self.config)
            .field("breakers", &self.breakers)
            .finish_non_exhaustive()
    }
}

impl PushDispatcher {
    /// Constructs a production [`PushDispatcher`] backed by [`ReqwestPushTransport`].
    pub fn new(
        config: PushDispatchConfig,
        targets: Arc<dyn PushTargetLookup>,
        blocks: Arc<dyn BlockCheckPort>,
        breakers: ExternalCircuitBreakers,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, AppError> {
        let transport: Arc<dyn PushHttpTransport> =
            Arc::new(ReqwestPushTransport::from_breakers(&breakers)?);
        Ok(Self::with_transport(
            config, targets, blocks, breakers, transport, clock,
        ))
    }

    /// Constructs a [`PushDispatcher`] with an injectable [`PushHttpTransport`] for unit tests.
    #[must_use]
    pub fn with_transport(
        config: PushDispatchConfig,
        targets: Arc<dyn PushTargetLookup>,
        blocks: Arc<dyn BlockCheckPort>,
        breakers: ExternalCircuitBreakers,
        transport: Arc<dyn PushHttpTransport>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            config,
            targets,
            blocks,
            breakers,
            transport,
            clock,
        }
    }

    /// Dispatches Zero-PII incoming call notifications (`APNs` `VoIP` `PushKit` + `FCM` High-Priority).
    ///
    /// Strictly refuses all dispatches when a bidirectional `user_blocks` relation exists (`US-006`).
    pub async fn dispatch_incoming_call(
        &self,
        req: &IncomingCallPushRequest,
    ) -> PushDispatchReport {
        if let Err(err) = req.validate() {
            warn!(
                service = "gateway",
                error_code = err.error_code().as_str(),
                "rejected invalid incoming call push request"
            );
            return PushDispatchReport::default();
        }
        let Some(devices) = self
            .load_allowed_devices(req.caller_user_id, req.recipient_user_id)
            .await
        else {
            return blocked_report();
        };
        let now_secs = self.clock.now_unix_secs();
        let plan = plan_incoming_call_dispatches(&self.config, &devices, req, now_secs);
        self.execute_plan(plan).await
    }

    /// Dispatches Zero-PII call cancel / `CallAnsweredElsewhere` notifications (`US-017`, `US-021`).
    pub async fn dispatch_call_cancel(&self, req: &CallCancelPushRequest) -> PushDispatchReport {
        if let Err(err) = req.validate() {
            warn!(
                service = "gateway",
                error_code = err.error_code().as_str(),
                "rejected invalid call cancel push request"
            );
            return PushDispatchReport::default();
        }
        let Some(devices) = self
            .load_allowed_devices(req.caller_user_id, req.recipient_user_id)
            .await
        else {
            return blocked_report();
        };
        let now_secs = self.clock.now_unix_secs();
        let plan = plan_call_cancel_dispatches(&self.config, &devices, req, now_secs);
        self.execute_plan(plan).await
    }

    /// Dispatches Zero-PII offline chat alert notifications (`APNs` Alert + `FCM` Data).
    pub async fn dispatch_message_alert(
        &self,
        req: &MessageAlertPushRequest,
    ) -> PushDispatchReport {
        if let Err(err) = req.validate() {
            warn!(
                service = "gateway",
                error_code = err.error_code().as_str(),
                "rejected invalid message alert push request"
            );
            return PushDispatchReport::default();
        }
        let Some(devices) = self
            .load_allowed_devices(req.sender_user_id, req.recipient_user_id)
            .await
        else {
            return blocked_report();
        };
        let now_secs = self.clock.now_unix_secs();
        let plan = plan_message_alert_dispatches(&self.config, &devices, req, now_secs);
        self.execute_plan(plan).await
    }

    /// Checks bidirectional `user_blocks` (fail-closed on DB errors) and fetches active devices.
    /// Returns `None` when blocked by `user_blocks`.
    async fn load_allowed_devices(
        &self,
        sender_id: Uuid,
        recipient_id: Uuid,
    ) -> Option<Vec<super::types::PushDeviceTarget>> {
        match self.check_user_block(sender_id, recipient_id).await {
            BlockStatus::Blocked => None,
            BlockStatus::LookupFailed => Some(Vec::new()),
            BlockStatus::Allowed => Some(self.fetch_recipient_devices(recipient_id).await),
        }
    }

    async fn check_user_block(&self, sender_id: Uuid, recipient_id: Uuid) -> BlockStatus {
        match self
            .blocks
            .is_blocked_either_way(sender_id, recipient_id)
            .await
        {
            Ok(true) => {
                log_blocked_push(sender_id, recipient_id);
                BlockStatus::Blocked
            }
            Ok(false) => BlockStatus::Allowed,
            Err(err) => {
                log_block_check_error(&err);
                BlockStatus::LookupFailed
            }
        }
    }

    async fn fetch_recipient_devices(
        &self,
        recipient_id: Uuid,
    ) -> Vec<super::types::PushDeviceTarget> {
        match self.targets.list_active_push_devices(recipient_id).await {
            Ok(devices) => devices,
            Err(err) => {
                warn!(
                    service = "gateway",
                    recipient_id = %recipient_id,
                    error_code = err.error_code().as_str(),
                    "failed to lookup recipient push devices; skipping push"
                );
                Vec::new()
            }
        }
    }

    async fn execute_plan(&self, plan: PlannedDispatches) -> PushDispatchReport {
        let mut report = PushDispatchReport {
            blocked_by_user_block: false,
            attempted: 0,
            delivered: 0,
            failed: 0,
            skipped_no_token: plan.skipped_no_token,
            skipped_circuit_open: 0,
            skipped_unconfigured: plan.skipped_unconfigured,
        };

        for request in plan.requests {
            let breaker = self.breaker_for(request.provider);
            let mut transport_invoked = false;
            let outcome = breaker
                .call(|| {
                    transport_invoked = true;
                    self.transport.send(&request)
                })
                .await;
            record_single_outcome(&mut report, &request, transport_invoked, outcome);
        }

        report
    }

    fn breaker_for(&self, provider: PushProvider) -> &CircuitBreaker {
        match provider {
            PushProvider::ApnsVoip | PushProvider::ApnsAlert => &self.breakers.push_apns,
            PushProvider::FcmData => &self.breakers.push_fcm,
        }
    }
}

enum BlockStatus {
    Allowed,
    Blocked,
    LookupFailed,
}

fn blocked_report() -> PushDispatchReport {
    PushDispatchReport {
        blocked_by_user_block: true,
        ..PushDispatchReport::default()
    }
}

fn log_blocked_push(sender_id: Uuid, recipient_id: Uuid) {
    counter!("push_blocked_by_user_block_total").increment(1);
    debug!(
        service = "gateway",
        sender_id = %sender_id,
        recipient_id = %recipient_id,
        "suppressed push dispatch due to bidirectional user_blocks"
    );
}

fn log_block_check_error(err: &AppError) {
    counter!("push_block_check_failed_total").increment(1);
    warn!(
        service = "gateway",
        error_code = err.error_code().as_str(),
        "block check failed; failing closed and skipping push dispatch"
    );
}

fn record_single_outcome(
    report: &mut PushDispatchReport,
    request: &PushTransportRequest,
    transport_invoked: bool,
    outcome: Result<(), AppError>,
) {
    let provider = request.provider.as_str();
    match outcome {
        Ok(()) => record_push_ok(report, provider),
        Err(AppError::ExternalUnavailable { service }) if !transport_invoked => {
            record_push_circuit_open(report, request.device_id, provider, service);
        }
        Err(err) => record_push_failure(report, request.device_id, provider, &err),
    }
}

fn record_push_ok(report: &mut PushDispatchReport, provider: &'static str) {
    report.attempted = report.attempted.saturating_add(1);
    report.delivered = report.delivered.saturating_add(1);
    counter!("push_dispatch_total", "provider" => provider, "status" => "ok").increment(1);
}

fn record_push_circuit_open(
    report: &mut PushDispatchReport,
    device_id: Uuid,
    provider: &'static str,
    service: &'static str,
) {
    report.skipped_circuit_open = report.skipped_circuit_open.saturating_add(1);
    counter!("push_dispatch_total", "provider" => provider, "status" => "circuit_open")
        .increment(1);
    warn!(
        service = "gateway",
        external_service = service,
        provider,
        device_id = %device_id,
        error_code = ErrorCode::ServiceUnavailable.as_str(),
        "skipped push delivery while circuit breaker is open"
    );
}

fn record_push_failure(
    report: &mut PushDispatchReport,
    device_id: Uuid,
    provider: &'static str,
    err: &AppError,
) {
    report.attempted = report.attempted.saturating_add(1);
    report.failed = report.failed.saturating_add(1);
    counter!("push_dispatch_total", "provider" => provider, "status" => "error").increment(1);
    warn!(
        service = "gateway",
        provider,
        device_id = %device_id,
        error_code = err.error_code().as_str(),
        "isolated push delivery failure"
    );
}
