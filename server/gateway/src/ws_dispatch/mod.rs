//! Production [`WsCommandDispatcher`] bridging Binary WebSocket sessions to `chat-sync-engine`,
//! VSA domain facades, `InProcessBroker` user fanout, and P2P call signaling (`WP-09`).

mod e2ee_send;
mod handlers;
mod media_mapper;
mod signaling;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use metrics::gauge;
use tokio::sync::{Semaphore, watch};
use tracing::{debug, warn};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::broker::{BrokerRecvError, BrokerTopic, MessageBroker};
use chat_sync_engine::group_fanout::{GroupFanoutService, GroupFanoutStore};
use chat_sync_engine::seq_allocator::{SeqAllocator, SeqStore};
use chat_sync_engine::tombstone::{TombstoneService, TombstoneStore};
use chat_sync_engine::watermark::{WatermarkStore, WatermarkSyncService};

use crate::middleware::RateLimitState;
use crate::modules::blocks::UserBlockChecker;
use crate::modules::conversations::ConversationsRepository;
use crate::modules::e2ee::E2eeRepository;
use crate::modules::media::MediaRepository;
use crate::signaling::CallSignalingManager;
use crate::ws::{AuthenticatedSession, WsCommandDispatcher, WsHub};

use handlers::{
    handle_batch_read_ack, handle_edit_message, handle_fetch_delta_range, handle_revoke_message,
    handle_send_message, handle_sync_watermarks, handle_typing_indicator,
};
use signaling::dispatch_call_signal;

/// Shared dependencies injected into [`GatewayWsDispatcher`].
#[derive(Debug)]
pub struct GatewayWsDeps<Sq, Wm, Tb, F>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    pub hub: Arc<WsHub>,
    pub broker: Arc<dyn MessageBroker>,
    pub conversations: Arc<dyn ConversationsRepository>,
    pub media: Arc<dyn MediaRepository>,
    pub block_checker: Arc<dyn UserBlockChecker>,
    pub rate_limiter: Arc<RateLimitState>,
    pub seq_allocator: Arc<SeqAllocator<Sq>>,
    pub watermark: Arc<WatermarkSyncService<Wm>>,
    pub tombstone: Arc<TombstoneService<Tb>>,
    pub group_fanout: Arc<GroupFanoutService<F>>,
    pub call_signaling: Arc<CallSignalingManager>,
    pub e2ee: Option<Arc<dyn E2eeRepository>>,
    pub clock: Arc<dyn Clock>,
}

#[derive(Debug)]
struct UserBrokerBridge {
    active_sessions: usize,
    stop_tx: watch::Sender<bool>,
}

/// Bounds concurrent background post-commit fanout DB lookups to protect `PgPool(20)`.
const MAX_CONCURRENT_ASYNC_FANOUTS: usize = 8;
/// Grace delay before evicting an abruptly disconnected device from active SFU/P2P calls
/// so brief WebSocket reconnects on the same `(user_id, device_id)` are not disrupted (`HRK-G3-P3-01`).
pub const DEFAULT_DISCONNECT_CALL_GRACE_DELAY: Duration = Duration::from_secs(3);

/// Concrete [`WsCommandDispatcher`] handling messaging, watermark sync, edit/revoke tombstones,
/// read receipts, typing indicators, P2P call signaling, and per-user broker fanout presence.
#[derive(Debug)]
pub struct GatewayWsDispatcher<Sq, Wm, Tb, F>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    deps: Arc<GatewayWsDeps<Sq, Wm, Tb, F>>,
    fanout_semaphore: Arc<Semaphore>,
    user_bridges: Mutex<HashMap<Uuid, UserBrokerBridge>>,
    disconnect_call_grace_delay: Duration,
}

impl<Sq, Wm, Tb, F> GatewayWsDispatcher<Sq, Wm, Tb, F>
where
    Sq: SeqStore,
    Wm: WatermarkStore,
    Tb: TombstoneStore,
    F: GroupFanoutStore,
{
    /// Constructs a new [`GatewayWsDispatcher`] wired to sync-engine and VSA facades.
    #[must_use]
    pub fn new(deps: GatewayWsDeps<Sq, Wm, Tb, F>) -> Self {
        Self {
            deps: Arc::new(deps),
            fanout_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_ASYNC_FANOUTS)),
            user_bridges: Mutex::new(HashMap::new()),
            disconnect_call_grace_delay: DEFAULT_DISCONNECT_CALL_GRACE_DELAY,
        }
    }

    /// Overrides the abrupt WS disconnect call/SFU eviction grace delay (e.g. for fast tests).
    #[must_use]
    pub const fn with_disconnect_call_grace_delay(mut self, grace_delay: Duration) -> Self {
        self.disconnect_call_grace_delay = grace_delay;
        self
    }

    /// Number of online users currently holding an active broker fanout bridge.
    #[must_use]
    pub fn online_user_count(&self) -> usize {
        self.lock_bridges().len()
    }

    fn lock_bridges(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, UserBrokerBridge>> {
        match self.user_bridges.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                warn!(
                    service = "gateway",
                    "user_bridges mutex poisoned; recovering"
                );
                poisoned.into_inner()
            }
        }
    }
}

#[async_trait]
impl<Sq, Wm, Tb, F> WsCommandDispatcher for GatewayWsDispatcher<Sq, Wm, Tb, F>
where
    Sq: SeqStore + 'static,
    Wm: WatermarkStore + 'static,
    Tb: TombstoneStore + 'static,
    F: GroupFanoutStore + 'static,
{
    async fn dispatch(
        &self,
        session: &AuthenticatedSession,
        _correlation_id: u64,
        payload: proto::WirePayload,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        let Some(body) = payload.body else {
            return Err(AppError::InvalidInput {
                message: "WirePayload missing body".to_owned(),
            });
        };
        dispatch_body(&self.deps, &self.fanout_semaphore, session, body).await
    }

    async fn on_connected(&self, session: &AuthenticatedSession) {
        let spawn_stop_rx = {
            let mut map = self.lock_bridges();
            if let Some(entry) = map.get_mut(&session.user_id) {
                entry.active_sessions = entry.active_sessions.saturating_add(1);
                None
            } else {
                let (stop_tx, stop_rx) = watch::channel(false);
                map.insert(
                    session.user_id,
                    UserBrokerBridge {
                        active_sessions: 1,
                        stop_tx,
                    },
                );
                record_online_users_gauge(map.len());
                Some(stop_rx)
            }
        };

        let replayed = self
            .deps
            .call_signaling
            .replay_ringing_invite_for_session(session);
        if replayed > 0 {
            debug!(
                service = "gateway",
                user_id = %session.user_id,
                device_id = %session.device_id,
                replayed,
                "replayed active ringing CallInvite on WS connect"
            );
        }

        let Some(stop_rx) = spawn_stop_rx else {
            return;
        };

        let user_id = session.user_id;
        let hub = Arc::clone(&self.deps.hub);
        match self.deps.broker.subscribe(BrokerTopic::User(user_id)).await {
            Ok(sub) => {
                tokio::spawn(run_user_broker_bridge(hub, user_id, sub, stop_rx));
            }
            Err(err) => {
                warn!(
                    service = "gateway",
                    user_id = %user_id,
                    error_code = err.error_code().as_str(),
                    "failed to subscribe user WebSocket fanout bridge"
                );
            }
        }
    }

    async fn on_disconnected(&self, session: &AuthenticatedSession) {
        {
            let mut map = self.lock_bridges();
            let should_remove = if let Some(entry) = map.get_mut(&session.user_id) {
                entry.active_sessions = entry.active_sessions.saturating_sub(1);
                if entry.active_sessions == 0 {
                    // Watch receiver may already be dropped if bridge exited during drain.
                    let _ = entry.stop_tx.send(true);
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if should_remove {
                map.remove(&session.user_id);
                record_online_users_gauge(map.len());
            }
        }
        schedule_call_disconnect_cleanup(
            &self.deps.hub,
            &self.deps.call_signaling,
            session.user_id,
            session.device_id,
            self.disconnect_call_grace_delay,
        );
    }
}

fn schedule_call_disconnect_cleanup(
    hub: &Arc<WsHub>,
    call_signaling: &Arc<CallSignalingManager>,
    user_id: Uuid,
    device_id: Uuid,
    grace_delay: Duration,
) {
    if !call_signaling.has_device_call_activity(user_id, device_id) {
        return;
    }
    let hub = Arc::clone(hub);
    let call_signaling = Arc::clone(call_signaling);
    tokio::spawn(async move {
        if !grace_delay.is_zero() {
            let mut drain_rx = hub.subscribe_drain();
            tokio::select! {
                biased;
                changed = drain_rx.changed() => {
                    if changed.is_err() || *drain_rx.borrow() {
                        return;
                    }
                }
                () = tokio::time::sleep(grace_delay) => {}
            }
        }
        if hub.is_draining() || hub.is_device_online(user_id, device_id) {
            return;
        }
        if let Err(err) = call_signaling
            .evict_device_session(user_id, device_id)
            .await
        {
            warn!(
                service = "gateway",
                user_id = %user_id,
                device_id = %device_id,
                error_code = err.error_code().as_str(),
                "failed to evict disconnected device from active call/SFU session"
            );
        }
    });
}

async fn dispatch_body<Sq, Wm, Tb, F>(
    deps: &Arc<GatewayWsDeps<Sq, Wm, Tb, F>>,
    fanout_semaphore: &Arc<Semaphore>,
    session: &AuthenticatedSession,
    body: wire_payload::Body,
) -> Result<Option<proto::WirePayload>, AppError>
where
    Sq: SeqStore + 'static,
    Wm: WatermarkStore + 'static,
    Tb: TombstoneStore + 'static,
    F: GroupFanoutStore + 'static,
{
    match body {
        wire_payload::Body::Ping(ping) => Ok(Some(proto::WirePayload {
            body: Some(wire_payload::Body::Pong(proto::Pong {
                seq: ping.seq,
                server_time_ms: deps.clock.now_unix_millis(),
            })),
        })),
        wire_payload::Body::Pong(_) => Ok(None),
        wire_payload::Body::SendMessageRequest(req) => {
            handle_send_message(deps, fanout_semaphore, session, req).await
        }
        wire_payload::Body::EditMessageRequest(req) => {
            handle_edit_message(deps, session, req).await
        }
        wire_payload::Body::RevokeMessageRequest(req) => {
            handle_revoke_message(deps, session, req).await
        }
        wire_payload::Body::SyncWatermarksRequest(req) => {
            handle_sync_watermarks(deps, session, req).await
        }
        wire_payload::Body::FetchDeltaRangeRequest(req) => {
            handle_fetch_delta_range(deps, session, req).await
        }
        wire_payload::Body::BatchReadAck(req) => handle_batch_read_ack(deps, session, req).await,
        wire_payload::Body::TypingIndicator(req) => {
            handle_typing_indicator(deps, session, req).await
        }
        other => dispatch_call_signal(session, other, &deps.call_signaling).await,
    }
}

async fn run_user_broker_bridge(
    hub: Arc<WsHub>,
    user_id: Uuid,
    mut sub: chat_sync_engine::broker::BrokerSubscription,
    mut stop_rx: watch::Receiver<bool>,
) {
    let mut drain_rx = hub.subscribe_drain();
    loop {
        let should_continue = tokio::select! {
            biased;
            res = stop_rx.changed() => res.is_ok() && !*stop_rx.borrow(),
            res = drain_rx.changed() => res.is_ok() && !*drain_rx.borrow(),
            recv = sub.recv() => handle_bridge_recv(&hub, user_id, recv),
        };
        if !should_continue {
            break;
        }
    }
    debug!(service = "gateway", user_id = %user_id, "stopped user broker fanout bridge");
}

fn handle_bridge_recv(
    hub: &WsHub,
    user_id: Uuid,
    recv: Result<chat_sync_engine::broker::BrokerMessage, BrokerRecvError>,
) -> bool {
    match recv {
        Ok(msg) => {
            // Delivered count is informational; offline sessions recover via watermark sync.
            let _delivered = hub.route_broker_event(msg.topic, msg.event, &[]);
            true
        }
        Err(BrokerRecvError::Lagged { skipped }) => {
            warn!(
                service = "gateway",
                user_id = %user_id,
                skipped,
                "user broker fanout subscription lagged"
            );
            true
        }
        Err(BrokerRecvError::Closed) => false,
    }
}

#[allow(clippy::cast_precision_loss)]
fn record_online_users_gauge(count: usize) {
    gauge!("ws_online_users").set(count as f64);
}

#[cfg(test)]
mod tests;
