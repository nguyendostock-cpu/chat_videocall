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
use super::{
    MAX_CONSUMERS_PER_PEER, MAX_PRODUCERS_PER_PEER, MAX_TRANSPORTS_PER_PEER, RoomParticipantSlot,
    RoomStateKind,
};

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
            conversation_id: self.spec.conversation_id,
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

pub(super) fn ensure_peer_transport_quota(
    room: &RoomRecord,
    user_id: Uuid,
) -> Result<(), SfuError> {
    let count = room
        .transports
        .values()
        .filter(|t| t.user_id == user_id)
        .count();
    if count >= MAX_TRANSPORTS_PER_PEER {
        return Err(SfuError::InvalidInput {
            message: format!("peer transport quota exceeded (max {MAX_TRANSPORTS_PER_PEER})"),
        });
    }
    Ok(())
}

pub(super) fn ensure_peer_producer_quota(room: &RoomRecord, user_id: Uuid) -> Result<(), SfuError> {
    let count = room
        .producers
        .values()
        .filter(|p| p.user_id == user_id)
        .count();
    if count >= MAX_PRODUCERS_PER_PEER {
        return Err(SfuError::InvalidInput {
            message: format!("peer producer quota exceeded (max {MAX_PRODUCERS_PER_PEER})"),
        });
    }
    Ok(())
}

pub(super) fn ensure_peer_consumer_quota(
    room: &RoomRecord,
    user_id: Uuid,
    producer_id: Uuid,
) -> Result<(), SfuError> {
    if room
        .consumers
        .values()
        .any(|c| c.user_id == user_id && c.producer_id == producer_id)
    {
        return Err(SfuError::InvalidInput {
            message: format!("consumer already registered for producer {producer_id}"),
        });
    }
    let count = room
        .consumers
        .values()
        .filter(|c| c.user_id == user_id)
        .count();
    if count >= MAX_CONSUMERS_PER_PEER {
        return Err(SfuError::InvalidInput {
            message: format!("peer consumer quota exceeded (max {MAX_CONSUMERS_PER_PEER})"),
        });
    }
    Ok(())
}

/// Metadata captured for each producer closed when a peer leaves, is kicked, or disconnects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ClosedProducerInfo {
    pub(super) producer_id: Uuid,
    pub(super) kind: MediaKindParam,
    pub(super) source_kind: SfuTrackSourceKind,
}

pub(super) fn purge_peer_media_state(
    room: &mut RoomRecord,
    user_id: Uuid,
) -> Vec<ClosedProducerInfo> {
    let closed_producers: Vec<ClosedProducerInfo> = room
        .producers
        .values()
        .filter(|p| p.user_id == user_id)
        .map(|p| ClosedProducerInfo {
            producer_id: p.producer_id,
            kind: p.kind,
            source_kind: p.source_kind,
        })
        .collect();
    for info in &closed_producers {
        room.producers.remove(&info.producer_id);
    }
    room.consumers.retain(|_, c| {
        c.user_id != user_id
            && !closed_producers
                .iter()
                .any(|info| info.producer_id == c.producer_id)
    });
    room.transports.retain(|_, t| t.user_id != user_id);
    closed_producers
}

pub(super) fn build_producer_closed_events(
    room_id: &str,
    user_id: Uuid,
    closed_producers: &[ClosedProducerInfo],
) -> Result<Vec<SfuEmittedEvent>, SfuError> {
    let mut events = Vec::with_capacity(closed_producers.len());
    for info in closed_producers {
        let json_payload = encode_json(&serde_json::json!({
            "producer_id": info.producer_id,
            "user_id": user_id,
            "kind": info.kind,
            "source_kind": info.source_kind,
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
