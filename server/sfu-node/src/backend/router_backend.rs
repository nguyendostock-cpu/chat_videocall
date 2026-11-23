//! Production pure-Rust [`SfuRouterBackend`] implementing [`SfuMediaBackend`] (`ADR-009`, `WP-23`).

use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use metrics::counter;
use serde_json::json;
use tracing::{info, warn};
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::config::SfuConfig;

use crate::metrics::{METRIC_SFU_WORKER_RESTARTS_TOTAL, SfuMetricsSnapshot};
use crate::room::{ReconnectMediaNotice, SetLayersParams, SfuRoomRegistry};
use crate::router::{ForwardingPoolCounters, UdpForwardingPool};
use crate::svc::{
    ActiveSpeakerScore, SubscriberBweBudget, SubscriberLayerDecision,
    compute_subscriber_svc_decision,
};
use crate::token::SfuTokenVerifier;

use super::{
    SfuControlAction, SfuControlEnvelope, SfuControlOutcome, SfuEmittedEvent, SfuError,
    SfuEventKind, SfuHealthStatus, SfuMediaBackend, SfuRoomSpec, SfuRoomSummary, SfuRouterOptions,
};

/// Pure-Rust Zero-Decryption UDP RTP/SRTP router implementing [`SfuMediaBackend`].
#[derive(Debug)]
pub struct SfuRouterBackend {
    options: SfuRouterOptions,
    pub(super) registry: Mutex<SfuRoomRegistry>,
    pub(super) udp_pool: UdpForwardingPool,
}

impl SfuRouterBackend {
    /// Creates a new [`SfuRouterBackend`] from shared [`SfuConfig`], Ed25519 verifier, and clock.
    pub fn from_sfu_config(
        config: &SfuConfig,
        token_verifier: SfuTokenVerifier,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, SfuError> {
        let options = SfuRouterOptions::from_sfu_config(config)?;
        Self::with_options(options, token_verifier, clock)
    }

    /// Creates a new [`SfuRouterBackend`] from explicit [`SfuRouterOptions`].
    pub fn with_options(
        options: SfuRouterOptions,
        token_verifier: SfuTokenVerifier,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, SfuError> {
        let registry = SfuRoomRegistry::new(
            options.capacity,
            options.worker_count,
            token_verifier,
            Arc::clone(&clock),
        )?
        .with_bind_ip(options.bind_ip);
        let udp_pool = UdpForwardingPool::new(
            options.bind_ip,
            options.udp_ports,
            options.extension_mapping,
            options.speaker_hold_window_ms,
            clock,
        );
        Ok(Self {
            options,
            registry: Mutex::new(registry),
            udp_pool,
        })
    }

    /// Snapshots and emits live room/participant/paused/worker Prometheus gauges under the
    /// registry lock so `sfu_active_rooms` stays strictly linearizable under high churn (`OBS-P3-001`).
    pub fn metrics_snapshot(&self) -> Result<SfuMetricsSnapshot, SfuError> {
        let guard = self.lock_registry()?;
        Ok(self.record_gauges_locked(&guard))
    }

    /// Returns the exact count of currently allocated active SFU rooms (`OBS-P3-001`).
    pub fn active_room_count(&self) -> Result<usize, SfuError> {
        let guard = self.lock_registry()?;
        Ok(guard.active_room_count())
    }

    fn record_gauges_locked(&self, guard: &SfuRoomRegistry) -> SfuMetricsSnapshot {
        let counters = self.udp_pool.counters();
        let snap = guard.metrics_snapshot(
            counters.paused_consumers,
            counters.forwarded_packets,
            counters.dropped_packets,
        );
        snap.record_gauges();
        snap
    }

    /// Returns atomic packet forwarding/drop/pause counters from the UDP pool.
    #[must_use]
    pub fn forwarding_counters(&self) -> ForwardingPoolCounters {
        self.udp_pool.counters()
    }

    /// Records a deterministic RFC 6464 audio-level sample for active-speaker election.
    pub fn observe_audio_level(
        &self,
        room_id: &str,
        user_id: Uuid,
        audio_level_dbov: u8,
        voice_activity: bool,
    ) {
        self.udp_pool
            .observe_audio_level(room_id, user_id, audio_level_dbov, voice_activity);
    }

    /// Elects Top-4 `ACTIVE_SPEAKERS` for `room_id` and emits an `SfuEmittedEvent`.
    pub fn elect_active_speakers(&self, room_id: &str) -> Result<SfuEmittedEvent, SfuError> {
        let speakers = self.elect_active_speaker_scores(room_id)?;
        let top_user = speakers.first().map_or_else(Uuid::nil, |s| s.user_id);
        let speaker_ids: Vec<Uuid> = speakers.iter().map(|s| s.user_id).collect();
        let json_payload = serde_json::to_vec(&json!({
            "room_id": room_id,
            "speaker_user_ids": speaker_ids,
            "speakers": speakers,
        }))
        .map_err(|err| SfuError::Internal {
            message: format!("failed to serialize active speakers: {err}"),
        })?;
        Ok(SfuEmittedEvent {
            room_id: room_id.to_owned(),
            kind: SfuEventKind::ActiveSpeakers,
            peer_user_id: top_user,
            json_payload,
        })
    }

    /// Returns the Top-4 active speaker scores observed on `room_id`.
    pub fn elect_active_speaker_scores(
        &self,
        room_id: &str,
    ) -> Result<Vec<ActiveSpeakerScore>, SfuError> {
        {
            let guard = self.lock_registry()?;
            if !guard.list_rooms().iter().any(|r| r.room_id == room_id) {
                return Err(SfuError::RoomNotFound {
                    room_id: room_id.to_owned(),
                });
            }
        }
        Ok(self.udp_pool.elect_active_speakers(room_id))
    }

    /// Applies an independent BWE/viewport calculation to a single consumer without affecting peers.
    pub fn apply_subscriber_bwe(
        &self,
        room_id: &str,
        user_id: Uuid,
        consumer_id: Uuid,
        budget: SubscriberBweBudget,
    ) -> Result<SubscriberLayerDecision, SfuError> {
        let decision = compute_subscriber_svc_decision(budget);
        let params = SetLayersParams {
            consumer_id,
            spatial: Some(decision.layers.spatial),
            temporal: Some(decision.layers.temporal),
            estimated_downlink_kbps: Some(budget.estimated_downlink_kbps),
            visibility: Some(budget.visibility),
            is_active_speaker: Some(budget.is_active_speaker),
        };
        {
            let mut guard = self.lock_registry()?;
            let (layers, paused, _) =
                guard.set_consumer_layers(room_id, user_id, params, budget.is_active_speaker)?;
            self.udp_pool.set_consumer_layers(consumer_id, layers)?;
            self.udp_pool.set_consumer_paused(consumer_id, paused)?;
        }
        let _ = self.metrics_snapshot()?;
        Ok(decision)
    }

    /// Restarts `worker_id` and emits `ReconnectMedia` notices (`jitter_ms <= 2500`, `< 5s` SLA).
    pub async fn restart_worker(
        &self,
        worker_id: usize,
    ) -> Result<Vec<ReconnectMediaNotice>, SfuError> {
        let impacted_rooms = {
            let mut guard = self.lock_registry()?;
            guard.begin_worker_restart(worker_id)?
        };
        let _ = self.metrics_snapshot()?;
        counter!(METRIC_SFU_WORKER_RESTARTS_TOTAL).increment(1);

        tokio::task::yield_now().await;

        let notices = {
            let mut guard = self.lock_registry()?;
            guard.finish_worker_restart(worker_id, &impacted_rooms)?
        };
        let _ = self.metrics_snapshot()?;
        warn!(
            target: "chat_sfu_node::backend",
            worker_id,
            impacted_rooms = notices.len(),
            "SFU worker restarted; emitted ReconnectMedia notices"
        );
        Ok(notices)
    }

    /// Records a conversation-scoped member revocation (`>= 300s` TTL) surviving room reaping (`SEC-G3-H01`).
    pub fn record_member_revocation(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
        now_unix_secs: i64,
    ) -> Result<(), SfuError> {
        let mut guard = self.lock_registry()?;
        guard.record_member_revocation(conversation_id, user_id, now_unix_secs);
        Ok(())
    }

    /// Returns the configured [`SfuRouterOptions`].
    #[must_use]
    pub const fn options(&self) -> &SfuRouterOptions {
        &self.options
    }

    pub(super) fn lock_registry(&self) -> Result<MutexGuard<'_, SfuRoomRegistry>, SfuError> {
        self.registry.lock().map_err(|_| SfuError::Internal {
            message: "SFU registry mutex poisoned".to_owned(),
        })
    }
}

#[async_trait]
impl SfuMediaBackend for SfuRouterBackend {
    async fn health_check(&self) -> Result<SfuHealthStatus, SfuError> {
        let guard = self.lock_registry()?;
        let status = guard.health_status();
        let _ = self.record_gauges_locked(&guard);
        Ok(status)
    }

    async fn allocate_room(&self, spec: SfuRoomSpec) -> Result<SfuRoomSummary, SfuError> {
        let summary = {
            let mut guard = self.lock_registry()?;
            let summary = guard.allocate_room(spec)?;
            let _ = self.record_gauges_locked(&guard);
            summary
        };
        info!(
            target: "chat_sfu_node::backend",
            room_id = %summary.room_id,
            worker_id = summary.worker_id,
            "allocated SFU room"
        );
        Ok(summary)
    }

    async fn handle_control(&self, cmd: SfuControlEnvelope) -> Result<SfuControlOutcome, SfuError> {
        let outcome = if matches!(cmd.action, SfuControlAction::CreateTransport) {
            self.handle_create_transport(&cmd).await?
        } else {
            self.handle_sync_control(&cmd)?
        };
        let _ = self.metrics_snapshot()?;
        Ok(outcome)
    }

    async fn kick_participant(
        &self,
        room_id: &str,
        user_id: Uuid,
    ) -> Result<Vec<SfuEmittedEvent>, SfuError> {
        let (drop_routes, events) = {
            let mut guard = self.lock_registry()?;
            guard.kick_participant(room_id, user_id)?
        };
        self.udp_pool
            .remove_peer_routes(&drop_routes.room_id, drop_routes.user_id);
        let _ = self.metrics_snapshot()?;
        Ok(events)
    }

    async fn close_room(&self, room_id: &str) -> Result<(), SfuError> {
        {
            let mut guard = self.lock_registry()?;
            guard.close_room(room_id)?;
            self.udp_pool.remove_room_routes(room_id);
            let _ = self.record_gauges_locked(&guard);
        }
        Ok(())
    }

    async fn reap_empty_rooms(
        &self,
        now_unix_secs: i64,
        empty_timeout_secs: u64,
    ) -> Result<Vec<String>, SfuError> {
        let mut guard = self.lock_registry()?;
        let reaped = guard.reap_empty_rooms(now_unix_secs, empty_timeout_secs);
        for room_id in &reaped {
            self.udp_pool.remove_room_routes(room_id);
        }
        let _ = self.record_gauges_locked(&guard);
        Ok(reaped)
    }

    async fn list_rooms(&self) -> Result<Vec<SfuRoomSummary>, SfuError> {
        let guard = self.lock_registry()?;
        Ok(guard.list_rooms())
    }

    fn is_member_revoked(&self, conversation_id: Uuid, user_id: Uuid, now_unix_secs: i64) -> bool {
        self.registry
            .lock()
            .map(|guard| guard.is_member_revoked(conversation_id, user_id, now_unix_secs))
            .unwrap_or(false)
    }

    async fn evict_device_session(
        &self,
        user_id: Uuid,
        device_id: Uuid,
    ) -> Result<Vec<SfuEmittedEvent>, SfuError> {
        let (drops, events) = {
            let mut guard = self.lock_registry()?;
            guard.evict_device_session(user_id, device_id)?
        };
        for drop_item in &drops {
            self.udp_pool
                .remove_peer_routes(&drop_item.room_id, drop_item.user_id);
        }
        let _ = self.metrics_snapshot()?;
        Ok(events)
    }

    async fn disconnect_device_session(
        &self,
        user_id: Uuid,
        device_id: Uuid,
    ) -> Result<Vec<SfuEmittedEvent>, SfuError> {
        let (drops, events) = {
            let mut guard = self.lock_registry()?;
            guard.disconnect_device_session(user_id, device_id)?
        };
        for drop_item in &drops {
            self.udp_pool
                .remove_peer_routes(&drop_item.room_id, drop_item.user_id);
        }
        let _ = self.metrics_snapshot()?;
        Ok(events)
    }
}
