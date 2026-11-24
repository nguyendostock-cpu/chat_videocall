//! Mid-call `CLOSE_PRODUCER` action on `SfuRoomRegistry` (`LOW-G3-P3-01`, `ADR-010`, `WP-36`).
//!
//! Enforces strict producer ownership (anti-BOLA `403 FORBIDDEN`), removes the producer and any
//! dependent consumers without removing the peer's room membership or sibling producers, and emits
//! `SfuEventKind::ProducerClosed` with `kind` and `source_kind`.

use uuid::Uuid;

use crate::backend::{SfuControlAction, SfuControlOutcome, SfuError};

use super::control::{CloseProducerParams, encode_json};
use super::registry::SfuRoomRegistry;
use super::types::{ClosedProducerInfo, build_producer_closed_events, ensure_joined_member};

impl SfuRoomRegistry {
    /// Closes a single active producer owned by `user_id` without leaving `room_id`.
    pub fn close_producer(
        &mut self,
        room_id: &str,
        user_id: Uuid,
        params: CloseProducerParams,
    ) -> Result<(Uuid, SfuControlOutcome), SfuError> {
        let room = self.room_mut(room_id)?;
        ensure_joined_member(room, room_id, user_id)?;

        let Some(existing) = room.producers.get(&params.producer_id) else {
            return Err(SfuError::ProducerNotFound {
                room_id: room_id.to_owned(),
                producer_id: params.producer_id,
            });
        };
        if existing.user_id != user_id {
            return Err(SfuError::Forbidden {
                reason: "producer_ownership_mismatch",
            });
        }

        let Some(removed) = room.producers.remove(&params.producer_id) else {
            return Err(SfuError::ProducerNotFound {
                room_id: room_id.to_owned(),
                producer_id: params.producer_id,
            });
        };
        room.consumers
            .retain(|_, consumer| consumer.producer_id != removed.producer_id);

        let closed_info = ClosedProducerInfo {
            producer_id: removed.producer_id,
            kind: removed.kind,
            source_kind: removed.source_kind,
        };
        let events = build_producer_closed_events(room_id, user_id, &[closed_info])?;
        let json_result = encode_json(&serde_json::json!({
            "producer_id": removed.producer_id,
            "closed": true,
            "kind": removed.kind,
            "source_kind": removed.source_kind,
        }))?;

        Ok((
            removed.producer_id,
            SfuControlOutcome {
                room_id: room_id.to_owned(),
                action: SfuControlAction::CloseProducer,
                json_result,
                events,
            },
        ))
    }
}
