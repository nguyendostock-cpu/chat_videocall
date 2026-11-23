//! Transport, producer, consumer, pause/resume, and SVC layer actions on `SfuRoomRegistry`.

use std::net::SocketAddr;

use uuid::Uuid;

use crate::backend::{
    SfuControlAction, SfuControlOutcome, SfuEmittedEvent, SfuError, SfuEventKind, SfuLayerSelection,
};
use crate::router::TransportDirection;
use crate::svc::{SfuTrackSourceKind, SvcLayerTier};

use super::control::{
    ConnectTransportParams, ConsumeParams, ProduceParams, SetLayersParams,
    compute_updated_consumer_layers, encode_json,
};
use super::peer_addr::validate_remote_udp_addr;
use super::registry::SfuRoomRegistry;
use super::types::{
    ConsumerRecord, PreparedTransportRequest, ProducerRecord, TransportRecord,
    ensure_joined_member, ensure_peer_consumer_quota, ensure_peer_producer_quota,
    ensure_peer_transport_quota,
};

impl SfuRoomRegistry {
    /// Validates joined membership and per-peer transport quota before async UDP socket allocation.
    pub fn prepare_transport(
        &self,
        room_id: &str,
        user_id: Uuid,
    ) -> Result<PreparedTransportRequest, SfuError> {
        let room = self.room_ref(room_id)?;
        ensure_joined_member(room, room_id, user_id)?;
        ensure_peer_transport_quota(room, user_id)?;
        Ok(PreparedTransportRequest {
            transport_id: Uuid::now_v7(),
            worker_id: room.worker_id,
        })
    }

    /// Records a bound UDP transport for `user_id` inside `room_id`.
    pub fn commit_transport(
        &mut self,
        room_id: &str,
        user_id: Uuid,
        transport_id: Uuid,
        direction: TransportDirection,
        local_addr: SocketAddr,
    ) -> Result<SfuControlOutcome, SfuError> {
        let room = self.room_mut(room_id)?;
        ensure_joined_member(room, room_id, user_id)?;
        ensure_peer_transport_quota(room, user_id)?;
        let worker_id = room.worker_id;
        room.transports.insert(
            transport_id,
            TransportRecord {
                user_id,
                remote_addr: None,
            },
        );
        let json_result = encode_json(&serde_json::json!({
            "transport_id": transport_id,
            "direction": direction,
            "local_ip": local_addr.ip().to_string(),
            "local_port": local_addr.port(),
            "protocol": "udp",
            "worker_id": worker_id,
        }))?;
        Ok(SfuControlOutcome {
            room_id: room_id.to_owned(),
            action: SfuControlAction::CreateTransport,
            json_result,
            events: Vec::new(),
        })
    }

    /// Connects an existing transport owned by `user_id` to an optional peer UDP address.
    pub fn connect_transport(
        &mut self,
        room_id: &str,
        user_id: Uuid,
        params: ConnectTransportParams,
    ) -> Result<(Option<SocketAddr>, SfuControlOutcome), SfuError> {
        let remote_addr = params.resolve_remote_addr()?;
        if let Some(addr) = remote_addr {
            validate_remote_udp_addr(addr, self.allow_private_remote_addrs)?;
        }
        let room = self.room_mut(room_id)?;
        ensure_joined_member(room, room_id, user_id)?;
        let Some(transport) = room.transports.get_mut(&params.transport_id) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown transport {}", params.transport_id),
            });
        };
        if transport.user_id != user_id {
            return Err(SfuError::Unauthorized {
                reason: "transport_ownership_mismatch",
            });
        }
        transport.remote_addr = remote_addr;
        let json_result = encode_json(&serde_json::json!({
            "transport_id": params.transport_id,
            "connected": true,
            "remote_addr": remote_addr.map(|a| a.to_string()),
        }))?;
        Ok((
            remote_addr,
            SfuControlOutcome {
                room_id: room_id.to_owned(),
                action: SfuControlAction::ConnectTransport,
                json_result,
                events: Vec::new(),
            },
        ))
    }

    /// Registers a media producer (`audio`/`video`/`screen_share`) on an owned transport.
    pub fn register_producer(
        &mut self,
        room_id: &str,
        user_id: Uuid,
        params: ProduceParams,
    ) -> Result<(Uuid, u32, SfuControlOutcome), SfuError> {
        let room = self.room_mut(room_id)?;
        let slot = ensure_joined_member(room, room_id, user_id)?;
        if !slot.can_publish {
            return Err(SfuError::Unauthorized {
                reason: "publish_not_permitted",
            });
        }
        if matches!(params.source_kind, SfuTrackSourceKind::ScreenShare) && !slot.can_screen_share {
            return Err(SfuError::Unauthorized {
                reason: "screen_share_not_permitted",
            });
        }
        let Some(transport) = room.transports.get(&params.transport_id) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown transport {}", params.transport_id),
            });
        };
        if transport.user_id != user_id {
            return Err(SfuError::Unauthorized {
                reason: "transport_ownership_mismatch",
            });
        }
        ensure_peer_producer_quota(room, user_id)?;
        let ssrc = params.ssrc.unwrap_or_else(|| {
            room.next_ssrc_seed = room.next_ssrc_seed.wrapping_add(1).max(1);
            room.next_ssrc_seed
        });
        let producer_id = Uuid::now_v7();
        room.producers.insert(
            producer_id,
            ProducerRecord {
                producer_id,
                user_id,
                ssrc,
                kind: params.kind,
                source_kind: params.source_kind,
            },
        );
        let outcome = build_produce_outcome(room_id, user_id, producer_id, ssrc, params)?;
        Ok((producer_id, ssrc, outcome))
    }

    /// Registers a subscriber consumer for `params.producer_id` on an owned transport.
    pub fn register_consumer(
        &mut self,
        room_id: &str,
        user_id: Uuid,
        params: ConsumeParams,
    ) -> Result<(Uuid, SfuLayerSelection, SfuControlOutcome), SfuError> {
        let room = self.room_mut(room_id)?;
        ensure_joined_member(room, room_id, user_id)?;
        let Some(transport) = room.transports.get(&params.transport_id) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown transport {}", params.transport_id),
            });
        };
        if transport.user_id != user_id {
            return Err(SfuError::Unauthorized {
                reason: "transport_ownership_mismatch",
            });
        }
        let Some(producer) = room.producers.get(&params.producer_id).cloned() else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown producer {}", params.producer_id),
            });
        };
        ensure_peer_consumer_quota(room, user_id, producer.producer_id)?;
        let default_layers = SvcLayerTier::High720p.to_layer_selection();
        let layers = SfuLayerSelection::clamped(
            params.spatial.unwrap_or(default_layers.spatial),
            params.temporal.unwrap_or(default_layers.temporal),
        );
        let consumer_id = Uuid::now_v7();
        room.consumers.insert(
            consumer_id,
            ConsumerRecord {
                user_id,
                producer_id: producer.producer_id,
                producer_user_id: producer.user_id,
                track_kind: producer.source_kind,
                paused: params.paused,
                layers,
            },
        );
        let outcome = build_consume_outcome(room_id, consumer_id, &producer, params, layers)?;
        Ok((consumer_id, layers, outcome))
    }

    /// Toggles pause state for an owned consumer (`PAUSE_CONSUMER` / `RESUME_CONSUMER`).
    pub fn set_consumer_paused(
        &mut self,
        room_id: &str,
        user_id: Uuid,
        consumer_id: Uuid,
        paused: bool,
    ) -> Result<SfuControlOutcome, SfuError> {
        let room = self.room_mut(room_id)?;
        ensure_joined_member(room, room_id, user_id)?;
        let Some(consumer) = room.consumers.get_mut(&consumer_id) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown consumer {consumer_id}"),
            });
        };
        if consumer.user_id != user_id {
            return Err(SfuError::Unauthorized {
                reason: "consumer_ownership_mismatch",
            });
        }
        consumer.paused = paused;
        let json_result = encode_json(&serde_json::json!({
            "consumer_id": consumer_id,
            "paused": paused,
        }))?;
        Ok(SfuControlOutcome {
            room_id: room_id.to_owned(),
            action: if paused {
                SfuControlAction::PauseConsumer
            } else {
                SfuControlAction::ResumeConsumer
            },
            json_result,
            events: Vec::new(),
        })
    }

    /// Applies independent SVC/BWE layer limits to a single consumer (`SET_LAYERS`).
    pub fn set_consumer_layers(
        &mut self,
        room_id: &str,
        user_id: Uuid,
        params: SetLayersParams,
        is_active_speaker_override: bool,
    ) -> Result<(SfuLayerSelection, bool, SfuControlOutcome), SfuError> {
        let room = self.room_mut(room_id)?;
        ensure_joined_member(room, room_id, user_id)?;
        let Some(consumer) = room.consumers.get_mut(&params.consumer_id) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown consumer {}", params.consumer_id),
            });
        };
        if consumer.user_id != user_id {
            return Err(SfuError::Unauthorized {
                reason: "consumer_ownership_mismatch",
            });
        }
        let (layers, paused, tier) = compute_updated_consumer_layers(
            consumer.track_kind,
            consumer.layers,
            consumer.paused,
            params,
            is_active_speaker_override,
        );
        consumer.layers = layers;
        consumer.paused = paused;
        let json_result = encode_json(&serde_json::json!({
            "consumer_id": params.consumer_id,
            "spatial": layers.spatial,
            "temporal": layers.temporal,
            "paused": paused,
            "tier": tier.as_str(),
        }))?;
        Ok((
            layers,
            paused,
            SfuControlOutcome {
                room_id: room_id.to_owned(),
                action: SfuControlAction::SetLayers,
                json_result,
                events: Vec::new(),
            },
        ))
    }

    /// Looks up the `producer_user_id` for a consumer in `room_id`.
    pub fn consumer_producer_user(
        &self,
        room_id: &str,
        consumer_id: Uuid,
    ) -> Result<Uuid, SfuError> {
        let room = self.room_ref(room_id)?;
        room.consumers
            .get(&consumer_id)
            .map(|c| c.producer_user_id)
            .ok_or_else(|| SfuError::InvalidInput {
                message: format!("unknown consumer {consumer_id}"),
            })
    }
}

fn build_produce_outcome(
    room_id: &str,
    user_id: Uuid,
    producer_id: Uuid,
    ssrc: u32,
    params: ProduceParams,
) -> Result<SfuControlOutcome, SfuError> {
    let json_result = encode_json(&serde_json::json!({
        "producer_id": producer_id,
        "transport_id": params.transport_id,
        "ssrc": ssrc,
        "kind": params.kind,
        "source_kind": params.source_kind,
    }))?;
    let event_payload = encode_json(&serde_json::json!({
        "producer_id": producer_id,
        "user_id": user_id,
        "ssrc": ssrc,
        "kind": params.kind,
        "source_kind": params.source_kind,
    }))?;
    Ok(SfuControlOutcome {
        room_id: room_id.to_owned(),
        action: SfuControlAction::Produce,
        json_result,
        events: vec![SfuEmittedEvent {
            room_id: room_id.to_owned(),
            kind: SfuEventKind::NewProducer,
            peer_user_id: user_id,
            json_payload: event_payload,
        }],
    })
}

fn build_consume_outcome(
    room_id: &str,
    consumer_id: Uuid,
    producer: &ProducerRecord,
    params: ConsumeParams,
    layers: SfuLayerSelection,
) -> Result<SfuControlOutcome, SfuError> {
    let json_result = encode_json(&serde_json::json!({
        "consumer_id": consumer_id,
        "producer_id": producer.producer_id,
        "producer_user_id": producer.user_id,
        "transport_id": params.transport_id,
        "ssrc": producer.ssrc,
        "kind": producer.kind,
        "source_kind": producer.source_kind,
        "paused": params.paused,
        "spatial": layers.spatial,
        "temporal": layers.temporal,
    }))?;
    Ok(SfuControlOutcome {
        room_id: room_id.to_owned(),
        action: SfuControlAction::Consume,
        json_result,
        events: Vec::new(),
    })
}
