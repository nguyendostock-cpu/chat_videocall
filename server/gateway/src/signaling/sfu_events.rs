//! SFU room event broadcasting, `< 3s` mid-call `kick_participant`, and `ReconnectMedia` fanout.

use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sfu_node::{SfuEmittedEvent, SfuEventKind};

use crate::ws::FramePriority;

use super::CallSignalingManager;

impl CallSignalingManager {
    /// Evicts `user_id` from SFU `room_id` (`< 3s` SLA), blocks reconnect, and broadcasts `PEER_KICKED`.
    pub async fn kick_participant(&self, room_id: &str, user_id: Uuid) -> Result<usize, AppError> {
        let backend = self.require_sfu_backend()?;
        let remaining_peers = {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.mark_kicked(room_id, user_id)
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
        let room_ids = {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.remove_user_from_conv_upgrades(conversation_id, user_id);
            sfu_reg.rooms_for_conversation(conversation_id)
        };
        let mut total = 0_usize;
        for room_id in room_ids {
            total = total.saturating_add(self.kick_participant(&room_id, user_id).await?);
        }
        Ok(total)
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
