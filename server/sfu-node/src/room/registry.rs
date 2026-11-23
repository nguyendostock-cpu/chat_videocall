//! Synchronous SFU room allocation, join, and observability registry (`ADR-009`, `WP-23`).

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Arc;

use rand::RngExt as _;
use uuid::Uuid;

use chat_common::clock::Clock;

use crate::backend::{
    SfuControlAction, SfuControlOutcome, SfuEmittedEvent, SfuError, SfuEventKind, SfuHealthStatus,
    SfuRoomSpec, SfuRoomSummary,
};
use crate::metrics::SfuMetricsSnapshot;
use crate::token::SfuTokenVerifier;

use super::control::{JoinRequestParams, encode_json, parse_json_required};
use super::types::{ProducerInfoView, RoomRecord};
use super::{
    RoomCapacityPolicy, RoomParticipantSlot, RoomStateKind, SFU_REVOCATION_TTL_SECS, WorkerPool,
};

/// Core SFU room & worker registry coordinating capacity, token verification, kicks, and reaping.
#[derive(Debug)]
pub struct SfuRoomRegistry {
    policy: RoomCapacityPolicy,
    pub(super) worker_pool: WorkerPool,
    token_verifier: SfuTokenVerifier,
    pub(super) clock: Arc<dyn Clock>,
    pub(super) allow_private_remote_addrs: bool,
    pub(super) rooms: HashMap<String, RoomRecord>,
    pub(super) revoked_members: HashMap<(Uuid, Uuid), i64>,
    pub(super) revoked_by_room: HashMap<(String, Uuid), i64>,
    pub(super) revoked_devices: HashMap<(Uuid, Uuid), i64>,
}

impl SfuRoomRegistry {
    /// Constructs a validated registry with capacity policy, worker pool, verifier, and clock.
    pub fn new(
        policy: RoomCapacityPolicy,
        worker_count: usize,
        token_verifier: SfuTokenVerifier,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, SfuError> {
        policy.validate()?;
        let worker_pool = WorkerPool::new(worker_count)?;
        Ok(Self {
            policy,
            worker_pool,
            token_verifier,
            clock,
            allow_private_remote_addrs: false,
            rooms: HashMap::new(),
            revoked_members: HashMap::new(),
            revoked_by_room: HashMap::new(),
            revoked_devices: HashMap::new(),
        })
    }

    /// Configures remote UDP SSRF allowance from `bind_ip` (`true` only when `bind_ip.is_loopback()`).
    #[must_use]
    pub const fn with_bind_ip(mut self, bind_ip: IpAddr) -> Self {
        self.allow_private_remote_addrs = bind_ip.is_loopback();
        self
    }

    /// Records a conversation-scoped member revocation (`>= 300s` TTL) that survives room reaping.
    pub fn record_member_revocation(
        &mut self,
        conversation_id: Uuid,
        user_id: Uuid,
        now_unix_secs: i64,
    ) {
        self.prune_expired_revocations(now_unix_secs);
        if !conversation_id.is_nil() {
            let expires_at = now_unix_secs.saturating_add(SFU_REVOCATION_TTL_SECS);
            self.revoked_members
                .insert((conversation_id, user_id), expires_at);
        }
    }

    /// Returns `true` if `(conversation_id, user_id)` is still inside the post-kick revocation TTL.
    #[must_use]
    pub fn is_member_revoked(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
        now_unix_secs: i64,
    ) -> bool {
        if conversation_id.is_nil() {
            return false;
        }
        self.revoked_members
            .get(&(conversation_id, user_id))
            .is_some_and(|&expires_at| now_unix_secs < expires_at)
    }

    pub(super) fn is_room_user_revoked(
        &self,
        room_id: &str,
        conversation_id: Uuid,
        user_id: Uuid,
        now_unix_secs: i64,
    ) -> bool {
        if self.is_member_revoked(conversation_id, user_id, now_unix_secs) {
            return true;
        }
        self.revoked_by_room
            .get(&(room_id.to_owned(), user_id))
            .is_some_and(|&expires_at| now_unix_secs < expires_at)
    }

    pub(super) fn is_device_revoked(
        &self,
        user_id: Uuid,
        device_id: Uuid,
        now_unix_secs: i64,
    ) -> bool {
        self.revoked_devices
            .get(&(user_id, device_id))
            .is_some_and(|&expires_at| now_unix_secs < expires_at)
    }

    pub(super) fn prune_expired_revocations(&mut self, now_unix_secs: i64) {
        self.revoked_members.retain(|_, exp| *exp > now_unix_secs);
        self.revoked_by_room.retain(|_, exp| *exp > now_unix_secs);
        self.revoked_devices.retain(|_, exp| *exp > now_unix_secs);
    }

    /// Allocates a new room bounded by `policy.max_rooms` (`<= 10`) and `<= 16` participants.
    pub fn allocate_room(&mut self, spec: SfuRoomSpec) -> Result<SfuRoomSummary, SfuError> {
        if spec.room_id.trim().is_empty() {
            return Err(SfuError::InvalidInput {
                message: "room_id must not be empty".to_owned(),
            });
        }
        if spec.max_participants == 0 {
            return Err(SfuError::InvalidInput {
                message: "max_participants must be >= 1".to_owned(),
            });
        }
        if self.rooms.contains_key(&spec.room_id) {
            return Err(SfuError::InvalidInput {
                message: format!("SFU room {} already allocated", spec.room_id),
            });
        }
        if self.rooms.len() >= self.policy.max_rooms {
            return Err(SfuError::MaxRoomsReached {
                max_rooms: self.policy.max_rooms,
            });
        }
        let worker_id = self.worker_pool.assign_least_loaded()?;
        let effective_max = spec
            .max_participants
            .min(self.policy.max_participants_per_room);
        let initial_ssrc_seed: u32 = rand::rng().random_range(1..=u32::MAX);
        let room = RoomRecord {
            effective_max_participants: effective_max,
            worker_id,
            state: RoomStateKind::EmptySince(spec.created_at_unix_secs),
            participants: HashMap::new(),
            kicked_users: HashSet::new(),
            transports: HashMap::new(),
            producers: HashMap::new(),
            consumers: HashMap::new(),
            next_ssrc_seed: initial_ssrc_seed,
            spec,
        };
        let summary = room.summary();
        self.rooms.insert(summary.room_id.clone(), room);
        Ok(summary)
    }

    /// Authenticates `CallJoinToken`, checks kick blocklist and capacity (`<= 16`), and joins peer.
    pub fn join_peer(
        &mut self,
        room_id: &str,
        user_id: Uuid,
        device_id: Uuid,
        json_params: &[u8],
    ) -> Result<SfuControlOutcome, SfuError> {
        let params: JoinRequestParams = parse_json_required(json_params, "JOIN")?;
        let now = self.clock.now_unix_secs();
        let claims = self.token_verifier.verify_join_token_for_peer(
            &params.call_join_token,
            room_id,
            user_id,
            device_id,
            now,
        )?;

        if self.is_device_revoked(user_id, device_id, now) {
            return Err(SfuError::Unauthorized {
                reason: "device_session_revoked",
            });
        }
        let conversation_id = self.room_ref(room_id)?.spec.conversation_id;
        if self.is_room_user_revoked(room_id, conversation_id, user_id, now) {
            return Err(SfuError::PeerKicked {
                room_id: room_id.to_owned(),
                user_id,
            });
        }

        let room = self.room_mut(room_id)?;
        if room.kicked_users.contains(&user_id) {
            return Err(SfuError::PeerKicked {
                room_id: room_id.to_owned(),
                user_id,
            });
        }
        let prev_count = room.participants.len();
        if !room.participants.contains_key(&user_id)
            && prev_count >= usize::from(room.effective_max_participants)
        {
            return Err(SfuError::RoomCapacityReached {
                room_id: room_id.to_owned(),
                max_participants: room.effective_max_participants,
            });
        }

        let was_active_or_zero = matches!(room.state, RoomStateKind::Active) || prev_count == 0;
        room.participants.insert(
            user_id,
            RoomParticipantSlot {
                user_id,
                device_id,
                can_publish: claims.can_publish,
                can_screen_share: claims.can_screen_share,
                joined_at_unix_secs: now,
                kicked: false,
            },
        );
        room.update_empty_state(now, was_active_or_zero);

        build_join_outcome(
            room,
            room_id,
            user_id,
            device_id,
            claims.can_publish,
            claims.can_screen_share,
        )
    }

    /// Returns the exact count of currently allocated active SFU rooms (`OBS-P3-001`).
    #[must_use]
    pub fn active_room_count(&self) -> usize {
        self.rooms.len()
    }

    /// Lists active room summaries.
    #[must_use]
    pub fn list_rooms(&self) -> Vec<SfuRoomSummary> {
        self.rooms.values().map(RoomRecord::summary).collect()
    }

    /// Computes live `SfuHealthStatus`.
    #[must_use]
    pub fn health_status(&self) -> SfuHealthStatus {
        let healthy_workers = self.worker_pool.healthy_workers();
        let active_participants = self.rooms.values().map(|r| r.participants.len()).sum();
        SfuHealthStatus {
            healthy: healthy_workers > 0,
            active_workers: healthy_workers,
            active_rooms: self.active_room_count(),
            active_participants,
        }
    }

    /// Builds a `SfuMetricsSnapshot` combining room state with UDP pool counters.
    #[must_use]
    pub fn metrics_snapshot(
        &self,
        paused_consumers: usize,
        forwarded_packets: u64,
        dropped_packets: u64,
    ) -> SfuMetricsSnapshot {
        let health = self.health_status();
        SfuMetricsSnapshot {
            active_rooms: health.active_rooms,
            active_participants: health.active_participants,
            paused_consumers,
            active_workers: health.active_workers,
            forwarded_packets,
            dropped_packets,
        }
    }

    pub(super) fn room_ref(&self, room_id: &str) -> Result<&RoomRecord, SfuError> {
        self.rooms
            .get(room_id)
            .ok_or_else(|| SfuError::RoomNotFound {
                room_id: room_id.to_owned(),
            })
    }

    pub(super) fn room_mut(&mut self, room_id: &str) -> Result<&mut RoomRecord, SfuError> {
        self.rooms
            .get_mut(room_id)
            .ok_or_else(|| SfuError::RoomNotFound {
                room_id: room_id.to_owned(),
            })
    }
}

fn build_join_outcome(
    room: &RoomRecord,
    room_id: &str,
    user_id: Uuid,
    device_id: Uuid,
    can_publish: bool,
    can_screen_share: bool,
) -> Result<SfuControlOutcome, SfuError> {
    let producers: Vec<ProducerInfoView> = room
        .producers
        .values()
        .map(|p| ProducerInfoView {
            producer_id: p.producer_id,
            user_id: p.user_id,
            kind: p.kind,
            source_kind: p.source_kind,
            ssrc: p.ssrc,
        })
        .collect();
    let count = room.participants.len();
    let worker_id = room.worker_id;

    let json_result = encode_json(&serde_json::json!({
        "room_id": room_id,
        "user_id": user_id,
        "device_id": device_id,
        "worker_id": worker_id,
        "can_publish": can_publish,
        "can_screen_share": can_screen_share,
        "participant_count": count,
        "active_producers": producers,
    }))?;
    let media_ready_payload = encode_json(&serde_json::json!({
        "room_id": room_id,
        "worker_id": worker_id,
        "participant_count": count,
    }))?;
    let peer_joined_payload = encode_json(&serde_json::json!({
        "user_id": user_id,
        "device_id": device_id,
        "can_publish": can_publish,
        "can_screen_share": can_screen_share,
    }))?;
    Ok(SfuControlOutcome {
        room_id: room_id.to_owned(),
        action: SfuControlAction::Join,
        json_result,
        events: vec![
            SfuEmittedEvent {
                room_id: room_id.to_owned(),
                kind: SfuEventKind::MediaReady,
                peer_user_id: user_id,
                json_payload: media_ready_payload,
            },
            SfuEmittedEvent {
                room_id: room_id.to_owned(),
                kind: SfuEventKind::PeerJoined,
                peer_user_id: user_id,
                json_payload: peer_joined_payload,
            },
        ],
    })
}
