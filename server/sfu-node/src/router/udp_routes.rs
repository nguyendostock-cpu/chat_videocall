//! Producer/consumer route registration, SVC/pause updates, and speaker observation (`WP-23`).

use uuid::Uuid;

use crate::backend::{SfuError, SfuLayerSelection};
use crate::svc::{ActiveSpeakerScore, ActiveSpeakerTracker, SfuTrackSourceKind};

use super::udp_forwarding::{ConsumerRoute, ProducerRoute, remove_transport_routes};
use super::udp_pool::{UdpForwardingPool, lock_err};

impl UdpForwardingPool {
    /// Registers a producer `(transport_id, ssrc)` route for incoming SRTP packets.
    pub fn register_producer(
        &self,
        room_id: &str,
        user_id: Uuid,
        producer_id: Uuid,
        transport_id: Uuid,
        ssrc: u32,
        _track_kind: SfuTrackSourceKind,
    ) -> Result<(), SfuError> {
        let mut guard = self
            .table
            .write()
            .map_err(|_| lock_err("forwarding table"))?;
        let key = (transport_id, ssrc);
        if guard.producers.contains_key(&key) {
            return Err(SfuError::InvalidInput {
                message: format!("SSRC {ssrc} already registered on transport {transport_id}"),
            });
        }
        guard.producers.insert(
            key,
            ProducerRoute {
                room_id: room_id.to_owned(),
                user_id,
                consumer_ids: Vec::new(),
            },
        );
        guard.producer_keys.insert(producer_id, key);
        Ok(())
    }

    /// Subscribes a consumer on `consumer_transport_id` to `producer_id`.
    pub fn register_consumer(
        &self,
        consumer_id: Uuid,
        producer_id: Uuid,
        consumer_transport_id: Uuid,
        allowed_layer: SfuLayerSelection,
        paused: bool,
    ) -> Result<(), SfuError> {
        let mut guard = self
            .table
            .write()
            .map_err(|_| lock_err("forwarding table"))?;
        let Some(&producer_key) = guard.producer_keys.get(&producer_id) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown producer {producer_id}"),
            });
        };
        if !guard.transports.contains_key(&consumer_transport_id) {
            return Err(SfuError::InvalidInput {
                message: format!("unknown consumer transport {consumer_transport_id}"),
            });
        }
        guard.consumers.insert(
            consumer_id,
            ConsumerRoute {
                producer_key,
                transport_id: consumer_transport_id,
                allowed_layer,
                paused,
            },
        );
        if let Some(producer) = guard.producers.get_mut(&producer_key) {
            producer.consumer_ids.push(consumer_id);
        }
        self.recompute_paused_count(&guard);
        Ok(())
    }

    /// Updates pause state for a single consumer without touching other subscribers.
    pub fn set_consumer_paused(&self, consumer_id: Uuid, paused: bool) -> Result<(), SfuError> {
        let mut guard = self
            .table
            .write()
            .map_err(|_| lock_err("forwarding table"))?;
        let Some(consumer) = guard.consumers.get_mut(&consumer_id) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown consumer {consumer_id}"),
            });
        };
        consumer.paused = paused;
        self.recompute_paused_count(&guard);
        Ok(())
    }

    /// Updates the SVC layer filter for a single consumer independently.
    pub fn set_consumer_layers(
        &self,
        consumer_id: Uuid,
        layers: SfuLayerSelection,
    ) -> Result<(), SfuError> {
        let mut guard = self
            .table
            .write()
            .map_err(|_| lock_err("forwarding table"))?;
        let Some(consumer) = guard.consumers.get_mut(&consumer_id) else {
            return Err(SfuError::InvalidInput {
                message: format!("unknown consumer {consumer_id}"),
            });
        };
        consumer.allowed_layer = SfuLayerSelection::clamped(layers.spatial, layers.temporal);
        Ok(())
    }

    /// Removes a single closed producer and all consumers subscribed to it without closing the
    /// peer's underlying UDP transport or sibling producers (`CLOSE_PRODUCER`).
    pub fn remove_producer(&self, producer_id: Uuid) -> bool {
        let Ok(mut guard) = self.table.write() else {
            return false;
        };
        let Some(producer_key) = guard.producer_keys.remove(&producer_id) else {
            return false;
        };
        if let Some(route) = guard.producers.remove(&producer_key) {
            for cid in &route.consumer_ids {
                guard.consumers.remove(cid);
            }
        }
        guard
            .consumers
            .retain(|_, consumer| consumer.producer_key != producer_key);
        self.recompute_paused_count(&guard);
        true
    }

    /// Removes a single transport socket and any attached routes without touching sibling transports.
    pub fn remove_transport(&self, transport_id: Uuid) {
        if let Ok(mut guard) = self.table.write() {
            remove_transport_routes(&mut guard, transport_id);
            self.recompute_paused_count(&guard);
        }
        self.stop_transport_tasks(&[transport_id]);
    }

    /// Removes all transports, producers, and consumers belonging to `user_id` in `room_id`.
    pub fn remove_peer_routes(&self, room_id: &str, user_id: Uuid) {
        let removed_transports = {
            let Ok(mut guard) = self.table.write() else {
                return;
            };
            let transport_ids: Vec<Uuid> = guard
                .transports
                .iter()
                .filter(|(_, entry)| entry.room_id == room_id && entry.user_id == user_id)
                .map(|(id, _)| *id)
                .collect();
            for tid in &transport_ids {
                remove_transport_routes(&mut guard, *tid);
            }
            self.recompute_paused_count(&guard);
            transport_ids
        };
        self.stop_transport_tasks(&removed_transports);
        if let Ok(mut spk) = self.speakers.write()
            && let Some(tracker) = spk.get_mut(room_id)
        {
            tracker.remove_peer(user_id);
        }
    }

    /// Removes all transports, routes, and speaker tracking for `room_id`.
    pub fn remove_room_routes(&self, room_id: &str) {
        let removed_transports = {
            let Ok(mut guard) = self.table.write() else {
                return;
            };
            let transport_ids: Vec<Uuid> = guard
                .transports
                .iter()
                .filter(|(_, entry)| entry.room_id == room_id)
                .map(|(id, _)| *id)
                .collect();
            for tid in &transport_ids {
                remove_transport_routes(&mut guard, *tid);
            }
            self.recompute_paused_count(&guard);
            transport_ids
        };
        self.stop_transport_tasks(&removed_transports);
        if let Ok(mut spk) = self.speakers.write() {
            spk.remove(room_id);
        }
    }

    /// Records an audio-level sample into the room's active-speaker tracker.
    pub fn observe_audio_level(
        &self,
        room_id: &str,
        user_id: Uuid,
        audio_level_dbov: u8,
        voice_activity: bool,
    ) {
        let now_ms = self.clock.now_unix_millis();
        if let Ok(mut spk) = self.speakers.write() {
            let tracker = spk
                .entry(room_id.to_owned())
                .or_insert_with(|| ActiveSpeakerTracker::new(self.speaker_hold_window_ms));
            tracker.observe_audio_level(user_id, audio_level_dbov, voice_activity, now_ms);
        }
    }

    /// Elects the current Top-4 `ACTIVE_SPEAKERS` for `room_id`.
    #[must_use]
    pub fn elect_active_speakers(&self, room_id: &str) -> Vec<ActiveSpeakerScore> {
        let now_ms = self.clock.now_unix_millis();
        let Ok(mut spk) = self.speakers.write() else {
            return Vec::new();
        };
        spk.get_mut(room_id)
            .map(|tracker| tracker.elect(now_ms))
            .unwrap_or_default()
    }
}
