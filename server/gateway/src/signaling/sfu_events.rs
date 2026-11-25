//! SFU room event broadcasting, `< 3s` mid-call `kick_participant`, session revocation eviction,
//! and `ReconnectMedia` fanout.

use std::sync::Arc;

use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::warn;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sfu_node::{SfuEmittedEvent, SfuEventKind};
use chat_sync_engine::broker::{BrokerEvent, BrokerRecvError, BrokerSubscription};

use crate::ws::FramePriority;

use super::CallSignalingManager;

impl CallSignalingManager {
    /// Evicts `user_id` from SFU `room_id` (`< 3s` SLA), blocks reconnect, and broadcasts `PEER_KICKED`.
    pub async fn kick_participant(&self, room_id: &str, user_id: Uuid) -> Result<usize, AppError> {
        let backend = self.require_sfu_backend()?;
        let now_unix_secs = self.deps.clock.now_unix_secs();
        let remaining_peers = {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.mark_kicked(room_id, user_id, now_unix_secs)
        };
        let events = backend
            .kick_participant(room_id, user_id)
            .await
            .map_err(AppError::from)?;

        let mut delivered = self.emit_sfu_events(&events);
        if events.is_empty() {
            let wire = peer_kicked_wire(room_id, user_id);
            delivered = delivered.saturating_add(self.deps.ws.send_to_user(
                user_id,
                &wire,
                FramePriority::Control,
            ));
            for &(peer_uid, peer_did) in &remaining_peers {
                delivered = delivered.saturating_add(self.deps.ws.send_to_device(
                    peer_uid,
                    peer_did,
                    &wire,
                    FramePriority::Control,
                ));
            }
        }
        Ok(delivered)
    }

    /// Evicts `user_id` from every SFU room & pending upgrade tied to `conversation_id` (`< 3s`).
    pub async fn kick_participant_from_conversation(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<usize, AppError> {
        let now_unix_secs = self.deps.clock.now_unix_secs();
        let room_ids = {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.record_conversation_revocation(conversation_id, user_id, now_unix_secs);
            sfu_reg.remove_user_from_conv_upgrades(conversation_id, user_id);
            sfu_reg.rooms_for_conversation(conversation_id)
        };
        let mut total = 0_usize;
        for room_id in room_ids {
            total = total.saturating_add(self.kick_participant(&room_id, user_id).await?);
        }
        Ok(total)
    }

    /// Returns `true` when `(user_id, device_id)` currently participates in any SFU room or
    /// owns an active/ringing 1-1 P2P call slot (`HRK-G3-P3-01`).
    #[must_use]
    pub fn has_device_call_activity(&self, user_id: Uuid, device_id: Uuid) -> bool {
        if self
            .lock_sfu_registry()
            .has_device_in_any_room(user_id, device_id)
        {
            return true;
        }
        self.lock_registry().has_device_call(user_id, device_id)
    }

    /// Returns `true` when `(user_id, device_id)` participates in any SFU room or owns a
    /// `Ringing` 1-1 P2P call slot (subject to the `3s` short disconnect grace delay).
    #[must_use]
    pub fn has_sfu_or_ringing_device_activity(&self, user_id: Uuid, device_id: Uuid) -> bool {
        if self
            .lock_sfu_registry()
            .has_device_in_any_room(user_id, device_id)
        {
            return true;
        }
        self.lock_registry()
            .has_ringing_device_call(user_id, device_id)
    }

    /// Evicts `(user_id, device_id)` from SFU rooms and any orphaned `Ringing` 1-1 P2P call
    /// (preserving `Active` 1-1 P2P calls governed by the `20s` epoch grace timer).
    pub async fn evict_sfu_and_ringing_device_session(
        &self,
        user_id: Uuid,
        device_id: Uuid,
    ) -> Result<usize, AppError> {
        let mut delivered = 0_usize;
        if let Ok(backend) = self.require_sfu_backend() {
            {
                let mut sfu_reg = self.lock_sfu_registry();
                let _ = sfu_reg.evict_device_session(user_id, device_id);
            }
            let events = backend
                .disconnect_device_session(user_id, device_id)
                .await
                .map_err(AppError::from)?;
            delivered = delivered.saturating_add(self.emit_sfu_events(&events));
        }
        let now_ms = self.deps.clock.now_unix_millis();
        let outcome = {
            let mut reg = self.lock_registry();
            reg.evict_orphaned_ringing_call_for_device(user_id, device_id, now_ms)
        };
        if let Some(outcome) = outcome {
            self.finalize_orphaned_p2p_outcome(outcome, now_ms).await;
        }
        Ok(delivered)
    }

    /// Evicts an abruptly disconnected `(user_id, device_id)` from all active SFU rooms (freeing
    /// `<= 16` slots, tearing down UDP sockets, emitting `PRODUCER_CLOSED` + `PEER_LEFT`) and
    /// cleans up any orphaned 1-1 P2P call owned by that device (`HRK-G3-P3-01`).
    pub async fn evict_device_session(
        &self,
        user_id: Uuid,
        device_id: Uuid,
    ) -> Result<usize, AppError> {
        let mut delivered = 0_usize;
        if let Ok(backend) = self.require_sfu_backend() {
            {
                let mut sfu_reg = self.lock_sfu_registry();
                let _ = sfu_reg.evict_device_session(user_id, device_id);
            }
            let events = backend
                .disconnect_device_session(user_id, device_id)
                .await
                .map_err(AppError::from)?;
            delivered = delivered.saturating_add(self.emit_sfu_events(&events));
        }
        self.cleanup_orphaned_p2p_for_device(user_id, device_id)
            .await;
        Ok(delivered)
    }

    /// Evicts a globally revoked `(user_id, device_id)` session from all active SFU rooms and
    /// immediately tears down its UDP forwarding sockets (`SEC-G3-M01`), plus orphaned P2P calls.
    pub async fn evict_revoked_session(
        &self,
        user_id: Uuid,
        device_id: Uuid,
    ) -> Result<usize, AppError> {
        let mut delivered = 0_usize;
        if let Ok(backend) = self.require_sfu_backend() {
            {
                let mut sfu_reg = self.lock_sfu_registry();
                let _ = sfu_reg.evict_device_session(user_id, device_id);
            }
            let events = backend
                .evict_device_session(user_id, device_id)
                .await
                .map_err(AppError::from)?;
            delivered = delivered.saturating_add(self.emit_sfu_events(&events));
        }
        self.cleanup_orphaned_p2p_for_device(user_id, device_id)
            .await;
        Ok(delivered)
    }

    async fn cleanup_orphaned_p2p_for_device(&self, user_id: Uuid, device_id: Uuid) {
        let now_ms = self.deps.clock.now_unix_millis();
        let outcome = {
            let mut reg = self.lock_registry();
            reg.evict_orphaned_call_for_device(user_id, device_id, now_ms)
        };
        if let Some(outcome) = outcome {
            self.finalize_orphaned_p2p_outcome(outcome, now_ms).await;
        }
    }

    /// Spawns a background listener draining `BrokerTopic::SessionRevocations` to tear down
    /// SFU UDP transports immediately upon logout, device revocation, account deletion, or admin kick.
    #[must_use]
    pub fn spawn_session_revocation_listener(
        self: &Arc<Self>,
        mut sub: BrokerSubscription,
        mut drain_rx: watch::Receiver<bool>,
    ) -> JoinHandle<()> {
        let manager = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    changed = drain_rx.changed() => {
                        if changed.is_err() || *drain_rx.borrow() {
                            break;
                        }
                    }
                    recv = sub.recv() => {
                        if !handle_sfu_revocation_msg(&manager, recv).await {
                            break;
                        }
                    }
                }
            }
        })
    }

    /// Broadcasts `ReconnectMedia` (67) with staggered bounded jitter (`<= max_jitter_ms`)
    /// to every active participant in `room_id` without closing their call window (`<= 5s`).
    #[must_use]
    pub fn broadcast_reconnect_media(
        &self,
        room_id: &str,
        reason: &str,
        max_jitter_ms: u32,
    ) -> usize {
        let participants = self.lock_sfu_registry().room_participants(room_id);
        let cap = max_jitter_ms.max(1);
        let mut delivered = 0_usize;
        for (idx, (uid, did)) in participants.into_iter().enumerate() {
            let idx_u32 = u32::try_from(idx).unwrap_or(0);
            let jitter_ms = idx_u32.saturating_mul(150) % (cap.saturating_add(1));
            let wire = proto::WirePayload {
                body: Some(wire_payload::Body::ReconnectMedia(proto::ReconnectMedia {
                    room_id: room_id.to_owned(),
                    jitter_ms,
                    reason: reason.to_owned(),
                })),
            };
            delivered = delivered.saturating_add(self.deps.ws.send_to_device(
                uid,
                did,
                &wire,
                FramePriority::Control,
            ));
        }
        delivered
    }

    /// Broadcasts `ReconnectMedia` across all active SFU rooms (e.g. worker restart / drain).
    #[must_use]
    pub fn broadcast_reconnect_media_all(&self, reason: &str, max_jitter_ms: u32) -> usize {
        let room_ids = self.lock_sfu_registry().all_room_ids();
        room_ids
            .into_iter()
            .map(|rid| self.broadcast_reconnect_media(&rid, reason, max_jitter_ms))
            .sum()
    }

    /// Translates SFU backend [`SfuEmittedEvent`]s into `SfuEvent` (66) frames (`FramePriority::Control`).
    #[must_use]
    pub fn emit_sfu_events(&self, events: &[SfuEmittedEvent]) -> usize {
        let mut delivered = 0_usize;
        for ev in events {
            let wire = proto::WirePayload {
                body: Some(wire_payload::Body::SfuEvent(proto::SfuEvent {
                    room_id: ev.room_id.clone(),
                    event_type: ev.kind.as_str().to_owned(),
                    peer_user_id: ev.peer_user_id.to_string(),
                    json_payload: ev.json_payload.clone(),
                })),
            };
            let participants = self.lock_sfu_registry().room_participants(&ev.room_id);
            let mut target_saw_peer = false;
            for &(uid, did) in &participants {
                if uid == ev.peer_user_id {
                    target_saw_peer = true;
                }
                delivered = delivered.saturating_add(self.deps.ws.send_to_device(
                    uid,
                    did,
                    &wire,
                    FramePriority::Control,
                ));
            }
            if !target_saw_peer
                && matches!(ev.kind, SfuEventKind::PeerKicked | SfuEventKind::MediaReady)
            {
                delivered = delivered.saturating_add(self.deps.ws.send_to_user(
                    ev.peer_user_id,
                    &wire,
                    FramePriority::Control,
                ));
            }
        }
        delivered
    }
}

async fn handle_sfu_revocation_msg(
    manager: &CallSignalingManager,
    recv: Result<chat_sync_engine::broker::BrokerMessage, BrokerRecvError>,
) -> bool {
    match recv {
        Ok(msg) => {
            if let BrokerEvent::SessionRevoked(sig) = msg.event {
                evict_revoked_signal(manager, sig.user_id, sig.device_id).await;
            }
            true
        }
        Err(BrokerRecvError::Lagged { skipped }) => {
            warn!(
                service = "gateway",
                skipped, "SFU session revocation broker subscription lagged"
            );
            true
        }
        Err(BrokerRecvError::Closed) => false,
    }
}

async fn evict_revoked_signal(manager: &CallSignalingManager, user_id: Uuid, device_id: Uuid) {
    if let Err(err) = manager.evict_revoked_session(user_id, device_id).await {
        warn!(
            service = "gateway",
            error_code = err.error_code().as_str(),
            "failed to evict revoked session from SFU rooms"
        );
    }
}

fn peer_kicked_wire(room_id: &str, user_id: Uuid) -> proto::WirePayload {
    proto::WirePayload {
        body: Some(wire_payload::Body::SfuEvent(proto::SfuEvent {
            room_id: room_id.to_owned(),
            event_type: SfuEventKind::PeerKicked.as_str().to_owned(),
            peer_user_id: user_id.to_string(),
            json_payload: Vec::new(),
        })),
    }
}
