//! Pure state machine for Make-Before-Break P2P-to-SFU upgrades & SFU room membership tracking
//! (`US-025`, `US-026`, `WP-24`). Zero I/O, zero locks held across `.await`.

use std::collections::HashMap;

use uuid::Uuid;

use chat_common::error::AppError;

use super::sfu_types::{MAX_SFU_ROOM_PARTICIPANTS, PendingSfuUpgrade, SfuRoomRecord};
use super::types::CallSession;

/// Result of recording a third-party `CallAnswer` on a pending upgrade.
#[derive(Debug, Clone)]
pub enum UpgradeAnswerOutcome {
    AllocateAndUpgrade {
        candidate_room_id: String,
        upgrade: PendingSfuUpgrade,
        accepting_user_id: Uuid,
        accepting_device_id: Uuid,
    },
    JoinAllocatedRoom {
        room_id: String,
        upgrade: PendingSfuUpgrade,
        accepting_user_id: Uuid,
        accepting_device_id: Uuid,
    },
}

/// Result of recording a third-party `CallReject` on a pending upgrade.
#[derive(Debug, Clone)]
pub enum UpgradeRejectOutcome {
    SingleInviteeDeclined {
        invite_call_id: String,
        initiator_user_id: Uuid,
        initiator_device_id: Uuid,
        declined_user_id: Uuid,
    },
    RolledBackAllDeclined {
        upgrade: Box<PendingSfuUpgrade>,
        declined_user_id: Uuid,
    },
}

/// Parameters required to start a pending Make-Before-Break P2P -> SFU upgrade.
#[derive(Debug, Clone)]
pub struct StartPendingUpgradeParams {
    pub initiator_user_id: Uuid,
    pub initiator_device_id: Uuid,
    pub initiator_display_name: String,
    pub invite_user_ids: Vec<Uuid>,
    pub max_participants_per_room: u16,
    pub now_ms: i64,
}

/// Pure registry tracking in-flight P2P->SFU upgrades and active SFU rooms.
#[derive(Debug, Default)]
pub struct SfuUpgradeRegistry {
    by_p2p_call: HashMap<String, PendingSfuUpgrade>,
    by_invite_call: HashMap<String, String>,
    pub(super) rooms: HashMap<String, SfuRoomRecord>,
    pub(super) rooms_by_conv: HashMap<Uuid, Vec<String>>,
    pub(super) revoked_members: HashMap<(Uuid, Uuid), i64>,
    pub(super) revoked_by_room: HashMap<(String, Uuid), i64>,
    upgrade_seq: u64,
}

impl SfuUpgradeRegistry {
    /// Returns `true` if `p2p_call_id` currently has an active pending SFU upgrade.
    #[must_use]
    pub fn has_pending_upgrade(&self, p2p_call_id: &str) -> bool {
        self.by_p2p_call.contains_key(p2p_call_id)
    }

    /// Registers a pending third-party invite while leaving the 1-1 P2P session intact.
    pub fn start_pending_upgrade(
        &mut self,
        p2p: &CallSession,
        params: StartPendingUpgradeParams,
    ) -> Result<PendingSfuUpgrade, AppError> {
        if self.by_p2p_call.contains_key(&p2p.call_id) {
            return Err(AppError::Conflict {
                message: "SFU upgrade already in progress for this call".to_owned(),
            });
        }
        let max_cap = usize::from(params.max_participants_per_room).min(MAX_SFU_ROOM_PARTICIPANTS);
        if 2_usize.saturating_add(params.invite_user_ids.len()) > max_cap {
            return Err(AppError::RoomCapacityReached);
        }
        for &uid in &params.invite_user_ids {
            if uid == p2p.caller_user_id || uid == p2p.callee_user_id {
                return Err(AppError::InvalidInput {
                    message: "cannot invite a participant already in the 1-1 call".to_owned(),
                });
            }
        }

        self.upgrade_seq = self.upgrade_seq.saturating_add(1);
        let invite_call_id = format!("{}:sfu-inv-{}", p2p.call_id, self.upgrade_seq);
        let upgrade = PendingSfuUpgrade {
            p2p_call_id: p2p.call_id.clone(),
            invite_call_id: invite_call_id.clone(),
            conversation_id: p2p.conversation_id,
            caller_user_id: p2p.caller_user_id,
            caller_device_id: p2p.caller_device_id,
            callee_user_id: p2p.callee_user_id,
            callee_device_id: p2p.callee_winning_device_id,
            initiator_user_id: params.initiator_user_id,
            initiator_device_id: params.initiator_device_id,
            initiator_display_name: params.initiator_display_name,
            media_kind: p2p.media_kind,
            pending_invitees: params.invite_user_ids,
            accepted_invitees: Vec::new(),
            allocated_room_id: None,
            created_at_ms: params.now_ms,
        };
        self.by_invite_call
            .insert(invite_call_id, p2p.call_id.clone());
        self.by_p2p_call
            .insert(p2p.call_id.clone(), upgrade.clone());
        Ok(upgrade)
    }

    /// Resolves whether `(call_id, actor_user_id)` targets an active pending upgrade invite.
    #[must_use]
    pub fn resolve_upgrade_p2p_id(&self, call_id: &str, actor_user_id: Uuid) -> Option<String> {
        if let Some(p2p_id) = self.by_invite_call.get(call_id)
            && self
                .by_p2p_call
                .get(p2p_id)
                .is_some_and(|u| u.pending_invitees.contains(&actor_user_id))
        {
            return Some(p2p_id.clone());
        }
        if let Some(upgrade) = self.by_p2p_call.get(call_id)
            && upgrade.pending_invitees.contains(&actor_user_id)
        {
            return Some(call_id.to_owned());
        }
        None
    }

    /// Records acceptance from a pending third-party invitee.
    pub fn apply_invitee_answer(
        &mut self,
        p2p_call_id: &str,
        actor_user_id: Uuid,
        actor_device_id: Uuid,
    ) -> Result<UpgradeAnswerOutcome, AppError> {
        let upgrade = self
            .by_p2p_call
            .get_mut(p2p_call_id)
            .ok_or(AppError::NotFound)?;
        let Some(pos) = upgrade
            .pending_invitees
            .iter()
            .position(|&uid| uid == actor_user_id)
        else {
            return Err(AppError::Forbidden);
        };
        upgrade.pending_invitees.remove(pos);
        upgrade
            .accepted_invitees
            .push((actor_user_id, actor_device_id));

        if let Some(ref existing_room_id) = upgrade.allocated_room_id {
            let room_id = existing_room_id.clone();
            let snapshot = upgrade.clone();
            if snapshot.pending_invitees.is_empty() {
                self.remove_pending_upgrade(p2p_call_id);
            }
            return Ok(UpgradeAnswerOutcome::JoinAllocatedRoom {
                room_id,
                upgrade: snapshot,
                accepting_user_id: actor_user_id,
                accepting_device_id: actor_device_id,
            });
        }

        self.upgrade_seq = self.upgrade_seq.saturating_add(1);
        let candidate_room_id = format!("sfu-up-{}-{}", p2p_call_id, self.upgrade_seq);
        Ok(UpgradeAnswerOutcome::AllocateAndUpgrade {
            candidate_room_id,
            upgrade: upgrade.clone(),
            accepting_user_id: actor_user_id,
            accepting_device_id: actor_device_id,
        })
    }

    /// Commits a successfully allocated SFU room into `rooms` and updates the pending upgrade.
    pub fn commit_room_allocation(
        &mut self,
        p2p_call_id: &str,
        room_id: String,
        conversation_id: Uuid,
        now_ms: i64,
    ) {
        let p2p_peers = self
            .by_p2p_call
            .get(p2p_call_id)
            .map(|upgrade| (upgrade.caller_user_id, upgrade.callee_user_id));
        self.ensure_room_record(
            room_id.clone(),
            conversation_id,
            Some(p2p_call_id.to_owned()),
            p2p_peers,
            now_ms,
        );
        let remove_pending = if let Some(upgrade) = self.by_p2p_call.get_mut(p2p_call_id) {
            upgrade.allocated_room_id = Some(room_id);
            upgrade.pending_invitees.is_empty()
        } else {
            false
        };
        if remove_pending {
            self.remove_pending_upgrade(p2p_call_id);
        }
    }

    /// Rolls back a failed SFU room allocation cleanly so 1-1 P2P continues uninterrupted.
    pub fn rollback_failed_upgrade(&mut self, p2p_call_id: &str) -> Option<PendingSfuUpgrade> {
        self.remove_pending_upgrade(p2p_call_id)
    }

    /// Records rejection from a pending third-party invitee and rolls back if none remain.
    pub fn apply_invitee_reject(
        &mut self,
        p2p_call_id: &str,
        actor_user_id: Uuid,
    ) -> Result<UpgradeRejectOutcome, AppError> {
        let upgrade = self
            .by_p2p_call
            .get_mut(p2p_call_id)
            .ok_or(AppError::NotFound)?;
        let Some(pos) = upgrade
            .pending_invitees
            .iter()
            .position(|&uid| uid == actor_user_id)
        else {
            return Err(AppError::Forbidden);
        };
        upgrade.pending_invitees.remove(pos);

        if upgrade.pending_invitees.is_empty() && upgrade.allocated_room_id.is_none() {
            let removed = self
                .remove_pending_upgrade(p2p_call_id)
                .ok_or(AppError::NotFound)?;
            return Ok(UpgradeRejectOutcome::RolledBackAllDeclined {
                upgrade: Box::new(removed),
                declined_user_id: actor_user_id,
            });
        }

        let invite_call_id = upgrade.invite_call_id.clone();
        let initiator_user_id = upgrade.initiator_user_id;
        let initiator_device_id = upgrade.initiator_device_id;
        if upgrade.pending_invitees.is_empty() {
            self.remove_pending_upgrade(p2p_call_id);
        }
        Ok(UpgradeRejectOutcome::SingleInviteeDeclined {
            invite_call_id,
            initiator_user_id,
            initiator_device_id,
            declined_user_id: actor_user_id,
        })
    }

    /// Removes pending upgrades that have exceeded `timeout_ms` (`45s`) without room allocation.
    pub fn collect_expired_upgrades(
        &mut self,
        now_ms: i64,
        timeout_ms: i64,
    ) -> Vec<PendingSfuUpgrade> {
        let cutoff = timeout_ms.max(1);
        let expired_ids: Vec<String> = self
            .by_p2p_call
            .values()
            .filter(|u| {
                u.allocated_room_id.is_none() && now_ms.saturating_sub(u.created_at_ms) >= cutoff
            })
            .map(|u| u.p2p_call_id.clone())
            .collect();
        expired_ids
            .into_iter()
            .filter_map(|id| self.remove_pending_upgrade(&id))
            .collect()
    }

    /// Cancels a pending upgrade if the parent 1-1 P2P call hangs up first.
    pub fn cancel_for_p2p_hangup(&mut self, p2p_call_id: &str) -> Option<PendingSfuUpgrade> {
        self.remove_pending_upgrade(p2p_call_id)
    }

    /// Removes `user_id` from any pending upgrades in `conversation_id` when kicked.
    pub fn remove_user_from_conv_upgrades(&mut self, conversation_id: Uuid, user_id: Uuid) {
        let keys: Vec<String> = self
            .by_p2p_call
            .iter()
            .filter(|(_, u)| u.conversation_id == conversation_id)
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            if let Some(u) = self.by_p2p_call.get_mut(&key) {
                u.pending_invitees.retain(|&uid| uid != user_id);
                if u.pending_invitees.is_empty() && u.allocated_room_id.is_none() {
                    self.remove_pending_upgrade(&key);
                }
            }
        }
    }

    fn remove_pending_upgrade(&mut self, p2p_call_id: &str) -> Option<PendingSfuUpgrade> {
        let removed = self.by_p2p_call.remove(p2p_call_id)?;
        self.by_invite_call.remove(&removed.invite_call_id);
        Some(removed)
    }
}
