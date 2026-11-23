//! Internal room state records and shared membership/media cleanup helpers.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;

use serde::Serialize;
use uuid::Uuid;

use crate::backend::{
    SfuEmittedEvent, SfuError, SfuEventKind, SfuLayerSelection, SfuRoomSpec, SfuRoomSummary,
};
use crate::svc::SfuTrackSourceKind;

use super::control::{MediaKindParam, encode_json};
use super::{RoomParticipantSlot, RoomStateKind};

/// Pre-validated room/worker context gathered prior to async UDP socket binding.
#[derive(Debug, Clone, Copy)]
pub struct PreparedTransportRequest {
    pub transport_id: Uuid,
    pub worker_id: usize,
}

/// Route identifiers dropped synchronously from `UdpForwardingPool` after registry mutation.
#[derive(Debug, Default, Clone)]
pub struct PeerRoutesToDrop {
    pub room_id: String,
    pub user_id: Uuid,
}

#[derive(Debug, Clone)]
pub(super) struct TransportRecord {
    pub(super) user_id: Uuid,
    pub(super) remote_addr: Option<SocketAddr>,
}

#[derive(Debug, Clone)]
pub(super) struct ProducerRecord {
    pub(super) producer_id: Uuid,
    pub(super) user_id: Uuid,
    pub(super) ssrc: u32,
    pub(super) kind: MediaKindParam,
    pub(super) source_kind: SfuTrackSourceKind,
}

#[derive(Debug, Clone)]
pub(super) struct ConsumerRecord {
    pub(super) user_id: Uuid,
    pub(super) producer_id: Uuid,
    pub(super) producer_user_id: Uuid,
    pub(super) track_kind: SfuTrackSourceKind,
    pub(super) paused: bool,
    pub(super) layers: SfuLayerSelection,
}

#[derive(Debug)]
pub(super) struct RoomRecord {
    pub(super) spec: SfuRoomSpec,
    pub(super) effective_max_participants: u16,
    pub(super) worker_id: usize,
    pub(super) state: RoomStateKind,
    pub(super) participants: HashMap<Uuid, RoomParticipantSlot>,
    pub(super) kicked_users: HashSet<Uuid>,
    pub(super) transports: HashMap<Uuid, TransportRecord>,
    pub(super) producers: HashMap<Uuid, ProducerRecord>,
    pub(super) consumers: HashMap<Uuid, ConsumerRecord>,
    pub(super) next_ssrc_seed: u32,
}

impl RoomRecord {
    pub(super) fn summary(&self) -> SfuRoomSummary {
        SfuRoomSummary {
            room_id: self.spec.room_id.clone(),
            participant_count: self.participants.len(),
            active_producers: self.producers.len(),
            worker_id: self.worker_id,
            created_at_unix_secs: self.spec.created_at_unix_secs,
        }
    }

    pub(super) fn update_empty_state(&mut self, now_unix_secs: i64, was_active_or_zero: bool) {
        if self.participants.len() > 1 {
            self.state = RoomStateKind::Active;
        } else if was_active_or_zero || !matches!(self.state, RoomStateKind::EmptySince(_)) {
            self.state = RoomStateKind::EmptySince(now_unix_secs);
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct ProducerInfoView {
    pub(super) producer_id: Uuid,
    pub(super) user_id: Uuid,
    pub(super) kind: MediaKindParam,
    pub(super) source_kind: SfuTrackSourceKind,
    pub(super) ssrc: u32,
}

pub(super) fn ensure_joined_member<'a>(
    room: &'a RoomRecord,
    room_id: &str,
    user_id: Uuid,
) -> Result<&'a RoomParticipantSlot, SfuError> {
    if room.kicked_users.contains(&user_id) {
        return Err(SfuError::PeerKicked {
            room_id: room_id.to_owned(),
            user_id,
        });
    }
    room.participants
        .get(&user_id)
        .ok_or_else(|| SfuError::PeerNotFound {
            room_id: room_id.to_owned(),
            user_id,
        })
}

pub(super) fn purge_peer_media_state(room: &mut RoomRecord, user_id: Uuid) -> Vec<Uuid> {
    let closed_producers: Vec<Uuid> = room
        .producers
        .iter()
        .filter(|(_, p)| p.user_id == user_id)
        .map(|(id, _)| *id)
        .collect();
    for pid in &closed_producers {
        room.producers.remove(pid);
    }
    room.consumers
        .retain(|_, c| c.user_id != user_id && !closed_producers.contains(&c.producer_id));
    room.transports.retain(|_, t| t.user_id != user_id);
    closed_producers
}

pub(super) fn build_producer_closed_events(
    room_id: &str,
    user_id: Uuid,
    producer_ids: &[Uuid],
) -> Result<Vec<SfuEmittedEvent>, SfuError> {
    let mut events = Vec::with_capacity(producer_ids.len());
    for producer_id in producer_ids {
        let json_payload = encode_json(&serde_json::json!({
            "producer_id": producer_id,
            "user_id": user_id,
        }))?;
        events.push(SfuEmittedEvent {
            room_id: room_id.to_owned(),
            kind: SfuEventKind::ProducerClosed,
            peer_user_id: user_id,
            json_payload,
        });
    }
    Ok(events)
}
