//! Abrupt WebSocket disconnect grace schedulers separating `20s` active 1-1 P2P call recovery
//! (`disconnect_epoch` 4-tuple on `by_call_id`, `BLK-W5-03`) from `3s` ringing/SFU cleanup.

use std::sync::Arc;
use std::time::Duration;

use tracing::warn;
use uuid::Uuid;

use crate::signaling::{CallSignalingManager, DEFAULT_ACTIVE_CALL_GRACE_SECS};
use crate::ws::WsHub;

/// Grace delay before evicting an abruptly disconnected device from `Ringing` calls or SFU rooms (`3s`).
pub const DEFAULT_DISCONNECT_CALL_GRACE_DELAY: Duration = Duration::from_secs(3);

/// Grace delay before evicting an abruptly disconnected device from an `Active` 1-1 P2P call (`20s`).
pub const ACTIVE_CALL_DISCONNECT_GRACE_DELAY: Duration =
    Duration::from_secs(DEFAULT_ACTIVE_CALL_GRACE_SECS as u64);

/// Schedules active-P2P `20s` epoch-guarded recovery and `3s` ringing/SFU eviction timers.
pub(super) fn schedule_disconnect_grace_cleanup(
    hub: &Arc<WsHub>,
    call_signaling: &Arc<CallSignalingManager>,
    user_id: Uuid,
    device_id: Uuid,
    sfu_ringing_grace_delay: Duration,
    active_p2p_grace_delay: Duration,
) {
    let grace_secs = u32::try_from(active_p2p_grace_delay.as_secs())
        .unwrap_or(DEFAULT_ACTIVE_CALL_GRACE_SECS)
        .max(1);
    if let Some(grace) =
        call_signaling.begin_active_p2p_disconnect_grace(user_id, device_id, grace_secs)
    {
        spawn_active_p2p_grace_timer(
            Arc::clone(hub),
            Arc::clone(call_signaling),
            grace.call_id,
            user_id,
            device_id,
            grace.captured_epoch,
            active_p2p_grace_delay,
        );
    }

    if call_signaling.has_sfu_or_ringing_device_activity(user_id, device_id) {
        spawn_sfu_ringing_grace_timer(
            Arc::clone(hub),
            Arc::clone(call_signaling),
            user_id,
            device_id,
            sfu_ringing_grace_delay,
        );
    }
}

fn spawn_active_p2p_grace_timer(
    hub: Arc<WsHub>,
    call_signaling: Arc<CallSignalingManager>,
    call_id: String,
    user_id: Uuid,
    device_id: Uuid,
    captured_epoch: u64,
    grace_delay: Duration,
) {
    tokio::spawn(async move {
        if !sleep_unless_draining(&hub, grace_delay).await {
            return;
        }
        let device_online = hub.is_device_online(user_id, device_id);
        let _evicted = call_signaling
            .evict_orphaned_p2p_by_epoch(
                &call_id,
                user_id,
                device_id,
                captured_epoch,
                device_online,
            )
            .await;
    });
}

fn spawn_sfu_ringing_grace_timer(
    hub: Arc<WsHub>,
    call_signaling: Arc<CallSignalingManager>,
    user_id: Uuid,
    device_id: Uuid,
    grace_delay: Duration,
) {
    tokio::spawn(async move {
        if !sleep_unless_draining(&hub, grace_delay).await {
            return;
        }
        if hub.is_device_online(user_id, device_id) {
            return;
        }
        if let Err(err) = call_signaling
            .evict_sfu_and_ringing_device_session(user_id, device_id)
            .await
        {
            warn!(
                service = "gateway",
                user_id = %user_id,
                device_id = %device_id,
                error_code = err.error_code().as_str(),
                "failed to evict disconnected device from ringing/SFU session"
            );
        }
    });
}

async fn sleep_unless_draining(hub: &WsHub, grace_delay: Duration) -> bool {
    if !grace_delay.is_zero() {
        let mut drain_rx = hub.subscribe_drain();
        tokio::select! {
            biased;
            changed = drain_rx.changed() => {
                if changed.is_err() || *drain_rx.borrow() {
                    return false;
                }
            }
            () = tokio::time::sleep(grace_delay) => {}
        }
    }
    !hub.is_draining()
}
