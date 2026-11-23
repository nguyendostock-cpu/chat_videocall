//! Peer leave/kick eviction, empty-room reaping, and worker restart lifecycle (`WP-23`).

use uuid::Uuid;

use crate::backend::{
    SfuControlAction, SfuControlOutcome, SfuEmittedEvent, SfuError, SfuEventKind,
};

use super::control::encode_json;
use super::registry::SfuRoomRegistry;
use super::types::{PeerRoutesToDrop, build_producer_closed_events, purge_peer_media_state};
use super::{DEFAULT_RECONNECT_MAX_JITTER_MS, ReconnectMediaNotice, RoomStateKind, WorkerPool};

impl SfuRoomRegistry {
    /// Removes a leaving peer and returns events + route drop marker.
    pub fn leave_peer(
        &mut self,
        room_id: &str,
        user_id: Uuid,
    ) -> Result<(PeerRoutesToDrop, SfuControlOutcome), SfuError> {
        let now = self.clock.now_unix_secs();
        let room = self.room_mut(room_id)?;
        if room.participants.remove(&user_id).is_none() {
            return Err(SfuError::PeerNotFound {
                room_id: room_id.to_owned(),
                user_id,
            });
        }
        let closed_producers = purge_peer_media_state(room, user_id);
        let was_active = matches!(room.state, RoomStateKind::Active);
        room.update_empty_state(now, was_active);

        let mut events = build_producer_closed_events(room_id, user_id, &closed_producers)?;
        events.push(SfuEmittedEvent {
            room_id: room_id.to_owned(),
            kind: SfuEventKind::PeerLeft,
            peer_user_id: user_id,
            json_payload: encode_json(&serde_json::json!({ "user_id": user_id }))?,
        });
        let json_result = encode_json(&serde_json::json!({
            "room_id": room_id,
            "user_id": user_id,
            "left": true,
            "closed_producer_ids": closed_producers,
        }))?;
        Ok((
            PeerRoutesToDrop {
                room_id: room_id.to_owned(),
                user_id,
            },
            SfuControlOutcome {
                room_id: room_id.to_owned(),
                action: SfuControlAction::Leave,
                json_result,
                events,
            },
        ))
    }

    /// Evicts `user_id`, adds them to `kicked_users` blocklist, and emits `ProducerClosed` + `PeerKicked`.
    pub fn kick_participant(
        &mut self,
        room_id: &str,
        user_id: Uuid,
    ) -> Result<(PeerRoutesToDrop, Vec<SfuEmittedEvent>), SfuError> {
        let now = self.clock.now_unix_secs();
        let room = self.room_mut(room_id)?;
        room.kicked_users.insert(user_id);
        room.participants.remove(&user_id);
        let closed_producers = purge_peer_media_state(room, user_id);
        let was_active = matches!(room.state, RoomStateKind::Active);
        room.update_empty_state(now, was_active);

        let mut events = build_producer_closed_events(room_id, user_id, &closed_producers)?;
        events.push(SfuEmittedEvent {
            room_id: room_id.to_owned(),
            kind: SfuEventKind::PeerKicked,
            peer_user_id: user_id,
            json_payload: encode_json(&serde_json::json!({
                "room_id": room_id,
                "user_id": user_id,
                "kicked": true,
            }))?,
        });
        Ok((
            PeerRoutesToDrop {
                room_id: room_id.to_owned(),
                user_id,
            },
            events,
        ))
    }

    /// Closes a room and releases its worker assignment.
    pub fn close_room(&mut self, room_id: &str) -> Result<(), SfuError> {
        let Some(room) = self.rooms.remove(room_id) else {
            return Err(SfuError::RoomNotFound {
                room_id: room_id.to_owned(),
            });
        };
        self.worker_pool.release_room(room.worker_id);
        Ok(())
    }

    /// Reaps all rooms at `<= 1` participant whose idle age meets or exceeds `empty_timeout_secs`.
    pub fn reap_empty_rooms(&mut self, now_unix_secs: i64, empty_timeout_secs: u64) -> Vec<String> {
        let expired_ids: Vec<String> = self
            .rooms
            .iter()
            .filter_map(|(room_id, room)| {
                if room.participants.len() > 1 {
                    return None;
                }
                let RoomStateKind::EmptySince(since) = room.state else {
                    return None;
                };
                let elapsed = u64::try_from(now_unix_secs.saturating_sub(since)).unwrap_or(0);
                (elapsed >= empty_timeout_secs).then(|| room_id.clone())
            })
            .collect();

        for room_id in &expired_ids {
            if let Some(room) = self.rooms.remove(room_id) {
                self.worker_pool.release_room(room.worker_id);
            }
        }
        expired_ids
    }

    /// Marks `worker_id` restarting and returns affected `room_id`s.
    pub fn begin_worker_restart(&mut self, worker_id: usize) -> Result<Vec<String>, SfuError> {
        self.worker_pool.mark_restarting(worker_id)?;
        let impacted: Vec<String> = self
            .rooms
            .iter_mut()
            .filter(|(_, room)| room.worker_id == worker_id)
            .map(|(id, room)| {
                room.state = RoomStateKind::Restarting;
                id.clone()
            })
            .collect();
        Ok(impacted)
    }

    /// Completes restart for `worker_id`, restores room states, and builds jittered `ReconnectMedia` notices.
    pub fn finish_worker_restart(
        &mut self,
        worker_id: usize,
        impacted_rooms: &[String],
    ) -> Result<Vec<ReconnectMediaNotice>, SfuError> {
        let now = self.clock.now_unix_secs();
        self.worker_pool.complete_restart(worker_id)?;
        for room_id in impacted_rooms {
            if let Some(room) = self.rooms.get_mut(room_id)
                && matches!(room.state, RoomStateKind::Restarting)
            {
                room.state = if room.participants.len() > 1 {
                    RoomStateKind::Active
                } else {
                    RoomStateKind::EmptySince(now)
                };
            }
        }
        Ok(WorkerPool::build_reconnect_notices(
            impacted_rooms,
            DEFAULT_RECONNECT_MAX_JITTER_MS,
        ))
    }
}
