//! Imperative shell orchestrating 1-1 P2P call signaling (`WP-15`, `US-017`, `US-006`).
//!
//! Coordinates [`CallRegistry`], [`DirectRoomChecker`], [`CallRateLimiter`], [`WsDeliverer`],
//! [`PushPort`], [`CallEventRecorder`], and injectable [`Clock`] with zero locks held across `.await`.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use metrics::counter;
use tokio::sync::watch;
use tracing::{debug, warn};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::push::CallCancelPushReason;
use crate::ws::{AuthenticatedSession, FramePriority};

use super::domain::CallRegistry;
use super::outcomes::InviteDecision;
use super::relay::{
    call_cancel_payload, cancel_replaced_glare_call, dispatch_accepted_invite, dispatch_answered,
    finalize_reject, finalize_timeout, record_and_broadcast_call_event, relay_ice_candidate,
    relay_ice_restart, relay_media_state, relay_ringing, send_cancel_push,
};
use super::repo::{CallEventRecorder, CallRateLimiter, DirectRoomChecker, PushPort, WsDeliverer};
use super::types::{
    DEFAULT_RING_TIMEOUT_MS, RedactedSignalSummary, ValidatedCallAnswer, ValidatedCallInvite,
    parse_call_id, sanitize_reason,
};

/// Default interval for the background `45s` ring-timeout sweeper task.
pub const DEFAULT_TIMEOUT_SWEEP_INTERVAL: Duration = Duration::from_secs(1);

/// Dependency bundle injected into [`CallSignalingManager`].
#[derive(Debug)]
pub struct CallSignalingDeps {
    pub room_checker: Arc<dyn DirectRoomChecker>,
    pub rate_limiter: Arc<dyn CallRateLimiter>,
    pub ws: Arc<dyn WsDeliverer>,
    pub push: Arc<dyn PushPort>,
    pub recorder: Arc<dyn CallEventRecorder>,
    pub clock: Arc<dyn Clock>,
    pub ring_timeout_ms: i64,
}

impl CallSignalingDeps {
    /// Returns a new dependency bundle using [`DEFAULT_RING_TIMEOUT_MS`] (`45_000 ms`).
    #[must_use]
    pub fn with_default_timeout(
        room_checker: Arc<dyn DirectRoomChecker>,
        rate_limiter: Arc<dyn CallRateLimiter>,
        ws: Arc<dyn WsDeliverer>,
        push: Arc<dyn PushPort>,
        recorder: Arc<dyn CallEventRecorder>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            room_checker,
            rate_limiter,
            ws,
            push,
            recorder,
            clock,
            ring_timeout_ms: DEFAULT_RING_TIMEOUT_MS,
        }
    }
}

/// Stateful 1-1 P2P call signaling coordinator ready for `WP-19a` wiring into `GatewayWsDispatcher`.
#[derive(Debug)]
pub struct CallSignalingManager {
    registry: Mutex<CallRegistry>,
    deps: CallSignalingDeps,
}

impl CallSignalingManager {
    /// Constructs a new [`CallSignalingManager`].
    #[must_use]
    pub fn new(deps: CallSignalingDeps) -> Self {
        Self {
            registry: Mutex::new(CallRegistry::default()),
            deps,
        }
    }

    /// Number of currently active or ringing 1-1 calls.
    #[must_use]
    pub fn active_call_count(&self) -> usize {
        self.lock_registry().active_call_count()
    }

    /// Returns `true` when `user_id` is currently busy in a 1-1 call.
    #[must_use]
    pub fn is_user_in_call(&self, user_id: Uuid) -> bool {
        self.lock_registry().is_user_in_call(user_id)
    }

    /// Replays an active `Ringing` `CallInvite` (with `sdp_offer`) to a newly connected callee
    /// WebSocket device (`HRK-G3-P2-03`), without holding the registry lock during WS delivery.
    #[must_use]
    pub fn replay_ringing_invite_for_session(&self, session: &AuthenticatedSession) -> usize {
        let now_ms = self.deps.clock.now_unix_millis();
        let maybe_wire = {
            let reg = self.lock_registry();
            reg.ringing_invite_for_callee(session.user_id, now_ms, self.deps.ring_timeout_ms)
        };
        let Some(wire) = maybe_wire else {
            return 0;
        };
        self.deps.ws.send_to_device(
            session.user_id,
            session.device_id,
            &wire,
            FramePriority::Control,
        )
    }

    /// Routes one authenticated 1-1 call signaling frame with Zero-PII logging.
    pub async fn handle_signal(
        &self,
        session: &AuthenticatedSession,
        body: wire_payload::Body,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        debug!(
            service = "gateway",
            user_id = %session.user_id,
            device_id = %session.device_id,
            signal = ?RedactedSignalSummary(&body),
            "handling 1-1 call signaling frame"
        );
        match body {
            wire_payload::Body::CallInvite(m) => self.handle_invite(session, m).await,
            wire_payload::Body::CallRinging(m) => {
                relay_ringing(&self.deps, &self.lock_registry(), session, &m)
            }
            wire_payload::Body::CallAnswer(m) => self.handle_answer(session, m).await,
            wire_payload::Body::CallReject(m) => self.handle_reject(session, &m).await,
            wire_payload::Body::CallCancel(m) => self.handle_cancel(session, &m).await,
            wire_payload::Body::CallHangup(m) => self.handle_hangup(session, &m).await,
            wire_payload::Body::CallIceCandidate(m) => {
                relay_ice_candidate(&self.deps, &self.lock_registry(), session, m)
            }
            wire_payload::Body::CallIceRestart(m) => {
                relay_ice_restart(&self.deps, &self.lock_registry(), session, m)
            }
            wire_payload::Body::CallMediaStateUpdate(m) => {
                relay_media_state(&self.deps, &self.lock_registry(), session, &m)
            }
            _ => Err(AppError::InvalidInput {
                message: "unsupported 1-1 call signaling payload".to_owned(),
            }),
        }
    }

    /// Sweeps ringing calls older than `ring_timeout_ms` (`45s`), emitting `CallTimeout`,
    /// dismissing push alerts, and recording `MESSAGE_TYPE_CALL_EVENT` (`missed`).
    pub async fn sweep_expired_ringing(&self) -> usize {
        let now_ms = self.deps.clock.now_unix_millis();
        let expired = {
            let mut reg = self.lock_registry();
            reg.collect_expired_ringing(now_ms, self.deps.ring_timeout_ms)
        };
        let count = expired.len();
        for timeout in expired {
            finalize_timeout(&self.deps, timeout, now_ms).await;
        }
        count
    }

    /// Spawns a periodic sweeper task that terminates cleanly on `drain_rx`.
    #[must_use]
    pub fn spawn_timeout_sweeper(
        self: &Arc<Self>,
        mut drain_rx: watch::Receiver<bool>,
        interval: Duration,
    ) -> tokio::task::JoinHandle<()> {
        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            ticker.tick().await;
            loop {
                tokio::select! {
                    biased;
                    changed = drain_rx.changed() => {
                        if changed.is_err() || *drain_rx.borrow() {
                            break;
                        }
                    }
                    _ = ticker.tick() => {
                        let _ = mgr.sweep_expired_ringing().await;
                    }
                }
            }
        })
    }

    async fn handle_invite(
        &self,
        session: &AuthenticatedSession,
        raw: proto::CallInvite,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        self.deps
            .rate_limiter
            .check_call_initiate(session.user_id)?;
        let now_ms = self.deps.clock.now_unix_millis();
        let invite = ValidatedCallInvite::parse(raw, now_ms)?;
        let room = self
            .deps
            .room_checker
            .verify_direct_call_allowed(session.user_id, invite.conversation_id)
            .await?;

        let decision = {
            let mut reg = self.lock_registry();
            reg.evaluate_invite(
                &invite,
                session.user_id,
                session.device_id,
                room.peer_user_id,
                now_ms,
            )?
        };
        match decision {
            InviteDecision::Accepted(call) => {
                dispatch_accepted_invite(&self.deps, &call, &invite, &room).await;
            }
            InviteDecision::Busy { call_id } => {
                counter!("call_signaling_busy_total").increment(1);
                let busy = proto::WirePayload {
                    body: Some(wire_payload::Body::CallBusy(proto::CallBusy { call_id })),
                };
                let _ = self.deps.ws.send_to_device(
                    session.user_id,
                    session.device_id,
                    &busy,
                    FramePriority::Control,
                );
            }
            InviteDecision::GlareIncomingLost { losing_call_id, .. } => {
                counter!("call_signaling_glare_resolved_total").increment(1);
                let cancel = call_cancel_payload(losing_call_id, "GLARE_LOST");
                let _ = self.deps.ws.send_to_device(
                    session.user_id,
                    session.device_id,
                    &cancel,
                    FramePriority::Control,
                );
            }
            InviteDecision::GlareExistingReplaced {
                replaced_call,
                new_call,
            } => {
                counter!("call_signaling_glare_resolved_total").increment(1);
                cancel_replaced_glare_call(&self.deps, &replaced_call, now_ms).await;
                dispatch_accepted_invite(&self.deps, &new_call, &invite, &room).await;
            }
        }
        Ok(None)
    }

    async fn handle_answer(
        &self,
        session: &AuthenticatedSession,
        raw: proto::CallAnswer,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        let parsed = ValidatedCallAnswer::parse(raw)?;
        let now_ms = self.deps.clock.now_unix_millis();
        let outcome = {
            let mut reg = self.lock_registry();
            reg.apply_answer(&parsed.call_id, session.user_id, session.device_id, now_ms)?
        };
        dispatch_answered(
            &self.deps,
            outcome,
            parsed.sdp_answer.expose().clone(),
            now_ms,
        )
        .await;
        Ok(None)
    }

    async fn handle_reject(
        &self,
        session: &AuthenticatedSession,
        raw: &proto::CallReject,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        let call_id = parse_call_id(&raw.call_id)?;
        let reason = sanitize_reason(&raw.reason, "DECLINED");
        let now_ms = self.deps.clock.now_unix_millis();
        let outcome = {
            let mut reg = self.lock_registry();
            reg.apply_reject(&call_id, session.user_id, now_ms)?
        };
        finalize_reject(&self.deps, &outcome, session.device_id, &reason, now_ms).await;
        Ok(None)
    }

    async fn handle_cancel(
        &self,
        session: &AuthenticatedSession,
        raw: &proto::CallCancel,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        let call_id = parse_call_id(&raw.call_id)?;
        let reason = sanitize_reason(&raw.reason, "CANCELED");
        let now_ms = self.deps.clock.now_unix_millis();
        let outcome = {
            let mut reg = self.lock_registry();
            reg.apply_cancel(&call_id, session.user_id, now_ms)?
        };
        let cancel_wire = call_cancel_payload(outcome.call_id.clone(), &reason);
        let _ =
            self.deps
                .ws
                .send_to_user(outcome.callee_user_id, &cancel_wire, FramePriority::Control);
        send_cancel_push(
            &self.deps,
            &outcome,
            CallCancelPushReason::Canceled,
            None,
            now_ms,
        )
        .await;
        record_and_broadcast_call_event(
            &self.deps,
            &outcome.record,
            outcome.caller_user_id,
            outcome.callee_user_id,
        )
        .await;
        Ok(None)
    }

    async fn handle_hangup(
        &self,
        session: &AuthenticatedSession,
        raw: &proto::CallHangup,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        let call_id = parse_call_id(&raw.call_id)?;
        let reason = sanitize_reason(&raw.reason, "NORMAL");
        let now_ms = self.deps.clock.now_unix_millis();
        let outcome = {
            let mut reg = self.lock_registry();
            reg.apply_hangup(&call_id, session.user_id, now_ms)?
        };
        let hangup_wire = proto::WirePayload {
            body: Some(wire_payload::Body::CallHangup(proto::CallHangup {
                call_id: outcome.call_id.clone(),
                reason,
            })),
        };
        let _ =
            self.deps
                .ws
                .send_to_user(outcome.peer_user_id, &hangup_wire, FramePriority::Control);
        if outcome.was_ringing {
            send_cancel_push(
                &self.deps,
                &outcome,
                CallCancelPushReason::Hangup,
                None,
                now_ms,
            )
            .await;
        }
        record_and_broadcast_call_event(
            &self.deps,
            &outcome.record,
            outcome.caller_user_id,
            outcome.callee_user_id,
        )
        .await;
        Ok(None)
    }

    fn lock_registry(&self) -> MutexGuard<'_, CallRegistry> {
        match self.registry.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                warn!(
                    service = "gateway",
                    "call signaling registry mutex poisoned; recovering"
                );
                poisoned.into_inner()
            }
        }
    }
}
