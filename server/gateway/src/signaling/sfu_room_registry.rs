//! Active SFU room & participant membership state methods on [`SfuUpgradeRegistry`].

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use chat_sfu_node::room::SFU_REVOCATION_TTL_SECS;

use super::active_calls::CandidateSfuRoom;
use super::sfu_types::SfuRoomRecord;
use super::sfu_upgrade::SfuUpgradeRegistry;

impl SfuUpgradeRegistry {
    /// Number of currently tracked active SFU rooms.
    #[must_use]
    pub fn active_room_count(&self) -> usize {
        self.rooms.len()
    }

    /// Checks whether `user_id` was kicked from `room_id` or its parent conversation within TTL.
    #[must_use]
    pub fn is_kicked(&self, room_id: &str, user_id: Uuid, now_unix_secs: i64) -> bool {
        if let Some(room) = self.rooms.get(room_id) {
            if room.kicked_users.contains(&user_id) {
                return true;
            }
            if !room.conversation_id.is_nil()
                && self
                    .revoked_members
                    .get(&(room.conversation_id, user_id))
                    .is_some_and(|&exp| now_unix_secs < exp)
            {
                return true;
            }
        }
        self.revoked_by_room
            .get(&(room_id.to_owned(), user_id))
            .is_some_and(|&exp| now_unix_secs < exp)
    }

    /// Records a conversation-scoped revocation (`>= 300s` TTL) surviving room reaping (`SEC-G3-H01`).
    pub fn record_conversation_revocation(
        &mut self,
        conversation_id: Uuid,
        user_id: Uuid,
        now_unix_secs: i64,
    ) {
        self.prune_expired_revocations(now_unix_secs);
        if !conversation_id.is_nil() {
            self.revoked_members.insert(
                (conversation_id, user_id),
                now_unix_secs.saturating_add(SFU_REVOCATION_TTL_SECS),
            );
        }
    }

    /// Drops expired revocation markers (`expires_at <= now_unix_secs`).
    pub fn prune_expired_revocations(&mut self, now_unix_secs: i64) {
        self.revoked_members.retain(|_, exp| *exp > now_unix_secs);
        self.revoked_by_room.retain(|_, exp| *exp > now_unix_secs);
    }

    /// Checks whether `user_id` is currently joined in `room_id`.
    #[must_use]
    pub fn is_joined(&self, room_id: &str, user_id: Uuid) -> bool {
        self.rooms
            .get(room_id)
            .is_some_and(|r| r.participants.contains_key(&user_id))
    }

    /// Records a verified participant joining an SFU room (auto-registers ad-hoc group rooms).
    pub fn record_join(
        &mut self,
        room_id: &str,
        conversation_id: Uuid,
        user_id: Uuid,
        device_id: Uuid,
        now_ms: i64,
    ) {
        let resolved_conv_id = resolve_room_conversation_id(room_id, conversation_id);
        self.ensure_room_record(room_id.to_owned(), resolved_conv_id, None, None, now_ms);
        if let Some(room) = self.rooms.get_mut(room_id) {
            room.participants.insert(user_id, device_id);
        }
    }

    /// Pure read-only RAM filter returning non-empty SFU rooms that `(user_id, device_id)` is
    /// not currently joined in and has not been kicked/revoked from (`HRK-W5-03`).
    #[must_use]
    pub fn list_candidate_rooms_for_user(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        now_unix_secs: i64,
    ) -> Vec<CandidateSfuRoom> {
        let mut candidates: Vec<CandidateSfuRoom> = self
            .rooms
            .values()
            .filter_map(|room| {
                let conv_id = resolve_room_conversation_id(&room.room_id, room.conversation_id);
                if conv_id.is_nil() || room.participants.is_empty() {
                    return None;
                }
                if room
                    .participants
                    .get(&user_id)
                    .is_some_and(|&joined_did| joined_did == device_id)
                {
                    return None;
                }
                if self.is_kicked(&room.room_id, user_id, now_unix_secs) {
                    return None;
                }
                Some(CandidateSfuRoom {
                    room_id: room.room_id.clone(),
                    conversation_id: conv_id,
                    participant_count: room.participants.len(),
                })
            })
            .collect();
        candidates.sort_by(|a, b| a.room_id.cmp(&b.room_id));
        candidates
    }

    /// Returns and clears `linked_p2p_call_id` once both original 1-1 P2P peers have joined the
    /// upgraded SFU room, completing Make-Before-Break cutover (`BLK-G3-P3-03`).
    pub fn take_completed_cutover_p2p_call_id(&mut self, room_id: &str) -> Option<String> {
        let room = self.rooms.get_mut(room_id)?;
        let (initiator_id, peer_id) = room.linked_p2p_peers?;
        if room.participants.contains_key(&initiator_id) && room.participants.contains_key(&peer_id)
        {
            room.linked_p2p_peers = None;
            return room.linked_p2p_call_id.take();
        }
        None
    }

    /// Returns `true` when `(user_id, device_id)` is currently joined in any active SFU room.
    #[must_use]
    pub fn has_device_in_any_room(&self, user_id: Uuid, device_id: Uuid) -> bool {
        self.rooms.values().any(|room| {
            room.participants
                .get(&user_id)
                .is_some_and(|&joined_did| device_id.is_nil() || joined_did == device_id)
        })
    }

    /// Removes a participant leaving an SFU room.
    pub fn record_leave(&mut self, room_id: &str, user_id: Uuid) {
        if let Some(room) = self.rooms.get_mut(room_id) {
            room.participants.remove(&user_id);
        }
    }

    /// Removes `user_id` from every active SFU room where the joined `device_id` matches (`SEC-G3-M01`).
    pub fn evict_device_session(&mut self, user_id: Uuid, device_id: Uuid) -> Vec<String> {
        let mut affected = Vec::new();
        for (room_id, room) in &mut self.rooms {
            let matches_device = room
                .participants
                .get(&user_id)
                .is_some_and(|&joined_did| device_id.is_nil() || joined_did == device_id);
            if matches_device {
                room.participants.remove(&user_id);
                affected.push(room_id.clone());
            }
        }
        affected
    }

    /// Marks `user_id` as kicked with TTL retention and returns remaining participants for fanout.
    pub fn mark_kicked(
        &mut self,
        room_id: &str,
        user_id: Uuid,
        now_unix_secs: i64,
    ) -> Vec<(Uuid, Uuid)> {
        self.prune_expired_revocations(now_unix_secs);
        let expires_at = now_unix_secs.saturating_add(SFU_REVOCATION_TTL_SECS);
        self.revoked_by_room
            .insert((room_id.to_owned(), user_id), expires_at);
        let Some(room) = self.rooms.get_mut(room_id) else {
            return Vec::new();
        };
        let conv_id = room.conversation_id;
        room.kicked_users.insert(user_id);
        room.participants.remove(&user_id);
        let remaining = room.participants.iter().map(|(&u, &d)| (u, d)).collect();
        if !conv_id.is_nil() {
            self.revoked_members.insert((conv_id, user_id), expires_at);
        }
        remaining
    }

    /// Lists all active `(user_id, device_id)` pairs in `room_id`.
    #[must_use]
    pub fn room_participants(&self, room_id: &str) -> Vec<(Uuid, Uuid)> {
        self.rooms
            .get(room_id)
            .map(|r| r.participants.iter().map(|(&u, &d)| (u, d)).collect())
            .unwrap_or_default()
    }

    /// Returns all active SFU `room_id`s associated with `conversation_id`.
    #[must_use]
    pub fn rooms_for_conversation(&self, conversation_id: Uuid) -> Vec<String> {
        self.rooms_by_conv
            .get(&conversation_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Returns all currently tracked SFU `room_id`s.
    #[must_use]
    pub fn all_room_ids(&self) -> Vec<String> {
        self.rooms.keys().cloned().collect()
    }

    /// Removes an SFU room record once reaped or closed, returning any unreleased linked P2P call ID.
    pub fn remove_room(&mut self, room_id: &str) -> Option<String> {
        let removed = self.rooms.remove(room_id)?;
        if let Some(list) = self.rooms_by_conv.get_mut(&removed.conversation_id) {
            list.retain(|id| id != room_id);
            if list.is_empty() {
                self.rooms_by_conv.remove(&removed.conversation_id);
            }
        }
        removed.linked_p2p_call_id
    }

    pub(super) fn ensure_room_record(
        &mut self,
        room_id: String,
        conversation_id: Uuid,
        linked_p2p_call_id: Option<String>,
        linked_p2p_peers: Option<(Uuid, Uuid)>,
        now_ms: i64,
    ) {
        if self.rooms.contains_key(&room_id) {
            return;
        }
        self.rooms.insert(
            room_id.clone(),
            SfuRoomRecord {
                room_id: room_id.clone(),
                conversation_id,
                linked_p2p_call_id,
                linked_p2p_peers,
                participants: HashMap::new(),
                kicked_users: HashSet::new(),
                created_at_ms: now_ms,
            },
        );
        if !conversation_id.is_nil() {
            self.rooms_by_conv
                .entry(conversation_id)
                .or_default()
                .push(room_id);
        }
    }
}

fn resolve_room_conversation_id(room_id: &str, conversation_id: Uuid) -> Uuid {
    if !conversation_id.is_nil() {
        return conversation_id;
    }
    room_id
        .strip_prefix("sfu-")
        .and_then(|raw| Uuid::parse_str(raw).ok())
        .filter(|id| !id.is_nil())
        .unwrap_or(Uuid::nil())
}
