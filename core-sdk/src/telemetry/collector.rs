//! Bounded, opt-in, sampled Zero-PII Remote Client Telemetry collector (`US-043`, `ADR-010`).

use std::collections::VecDeque;
use std::sync::Mutex;

use rand::RngExt as _;

use crate::telemetry::schema::{
    DEFAULT_SAMPLE_RATE_BPS, MAX_SAMPLE_RATE_BPS, MIN_SAMPLE_RATE_BPS, TelemetryBatchRequest,
    TelemetryEvent, TelemetryIngestResponse, TelemetryPlatform, TelemetryTransportMode,
    sanitize_app_version, sanitize_region_hint,
};
use crate::telemetry::{
    DEFAULT_TELEMETRY_OPT_IN, MAX_TELEMETRY_BATCH_EVENTS, TELEMETRY_SCHEMA_VERSION,
};
use crate::transport::{CoreErrorCode, HttpClient, TransportError};

/// Default memory ceiling for queued telemetry events before FIFO eviction.
pub const DEFAULT_TELEMETRY_QUEUE_CAPACITY: usize = 200;
/// Hard upper bound for in-memory queued telemetry events to keep client RAM tiny.
pub const MAX_TELEMETRY_QUEUE_CAPACITY: usize = 500;

/// Configuration for [`TelemetryCollector`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetryCollectorConfig {
    pub opt_in: bool,
    pub sample_rate_bps: u32,
    pub max_queue_events: usize,
    pub platform: TelemetryPlatform,
    pub app_version: String,
    pub region_hint: String,
    pub transport_mode: TelemetryTransportMode,
}

impl TelemetryCollectorConfig {
    /// Creates a privacy-preserving configuration (`opt_in = false`, `10%` sampling, `200`-event cap).
    #[must_use]
    pub fn new(platform: TelemetryPlatform, app_version: &str) -> Self {
        Self {
            opt_in: DEFAULT_TELEMETRY_OPT_IN,
            sample_rate_bps: DEFAULT_SAMPLE_RATE_BPS,
            max_queue_events: DEFAULT_TELEMETRY_QUEUE_CAPACITY,
            platform,
            app_version: sanitize_app_version(app_version),
            region_hint: "auto".to_owned(),
            transport_mode: TelemetryTransportMode::WssOnly,
        }
    }

    /// Normalizes sampling, queue bounds, and Zero-PII metadata strings.
    #[must_use]
    pub fn normalized(self) -> Self {
        Self {
            opt_in: self.opt_in,
            sample_rate_bps: self
                .sample_rate_bps
                .clamp(MIN_SAMPLE_RATE_BPS, MAX_SAMPLE_RATE_BPS),
            max_queue_events: self.max_queue_events.clamp(1, MAX_TELEMETRY_QUEUE_CAPACITY),
            platform: self.platform,
            app_version: sanitize_app_version(&self.app_version),
            region_hint: sanitize_region_hint(Some(&self.region_hint)),
            transport_mode: self.transport_mode,
        }
    }
}

/// Snapshot of collector state matching `TelemetryStatusDto` (`api-design.md` §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TelemetryCollectorStatus {
    pub opt_in_enabled: bool,
    pub sample_rate_bps: u32,
    pub queued_events: u32,
    pub dropped_events: u64,
    pub last_flushed_at_ms: Option<i64>,
}

#[derive(Debug)]
struct CollectorState {
    config: TelemetryCollectorConfig,
    queue: VecDeque<TelemetryEvent>,
    dropped_events: u64,
    last_flushed_at_ms: Option<i64>,
}

/// Thread-safe, memory-bounded, opt-in Zero-PII client telemetry collector (`US-043`).
#[derive(Debug)]
pub struct TelemetryCollector {
    state: Mutex<CollectorState>,
}

impl TelemetryCollector {
    /// Creates a collector with normalized bounds (`opt_in = false` unless explicitly enabled).
    #[must_use]
    pub fn new(config: TelemetryCollectorConfig) -> Self {
        let normalized = config.normalized();
        let initial_cap = normalized.max_queue_events.min(64);
        Self {
            state: Mutex::new(CollectorState {
                config: normalized,
                queue: VecDeque::with_capacity(initial_cap),
                dropped_events: 0,
                last_flushed_at_ms: None,
            }),
        }
    }

    /// Enables or disables remote telemetry opt-in; disabling immediately clears queued events.
    pub fn set_opt_in(&self, enabled: bool) {
        if let Ok(mut guard) = self.state.lock() {
            guard.config.opt_in = enabled;
            if !enabled {
                guard.queue.clear();
            }
        }
    }

    /// Updates sampling rate in basis points (`1..=10_000`).
    pub fn set_sample_rate_bps(&self, sample_rate_bps: u32) {
        if let Ok(mut guard) = self.state.lock() {
            guard.config.sample_rate_bps =
                sample_rate_bps.clamp(MIN_SAMPLE_RATE_BPS, MAX_SAMPLE_RATE_BPS);
        }
    }

    /// Updates the anonymous transport mode tag attached to future batches.
    pub fn set_transport_mode(&self, mode: TelemetryTransportMode) {
        if let Ok(mut guard) = self.state.lock() {
            guard.config.transport_mode = mode;
        }
    }

    /// Updates the sanitized region hint (`"auto"` if invalid).
    pub fn set_region_hint(&self, region: Option<&str>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.config.region_hint = sanitize_region_hint(region);
        }
    }

    /// Returns a snapshot of opt-in state, queue depth, drops, and last flush timestamp.
    #[must_use]
    pub fn status(&self) -> TelemetryCollectorStatus {
        self.state.lock().map_or(
            TelemetryCollectorStatus {
                opt_in_enabled: false,
                sample_rate_bps: DEFAULT_SAMPLE_RATE_BPS,
                queued_events: 0,
                dropped_events: 0,
                last_flushed_at_ms: None,
            },
            |guard| TelemetryCollectorStatus {
                opt_in_enabled: guard.config.opt_in,
                sample_rate_bps: guard.config.sample_rate_bps,
                queued_events: u32::try_from(guard.queue.len()).unwrap_or(u32::MAX),
                dropped_events: guard.dropped_events,
                last_flushed_at_ms: guard.last_flushed_at_ms,
            },
        )
    }

    /// Records a telemetry event using CSPRNG sampling; returns `true` if enqueued.
    pub fn record(&self, event: TelemetryEvent) -> bool {
        let mut rng = rand::rng();
        let roll_bps: u32 = rng.random_range(0..MAX_SAMPLE_RATE_BPS);
        self.record_with_sample_roll(event, roll_bps)
    }

    /// Deterministic sampling entrypoint (`roll_bps` in `0..10_000`); enqueues when `roll_bps < sample_rate_bps`.
    pub fn record_with_sample_roll(&self, event: TelemetryEvent, roll_bps: u32) -> bool {
        if event.validate().is_err() {
            return false;
        }
        let Ok(mut guard) = self.state.lock() else {
            return false;
        };
        if !guard.config.opt_in {
            return false;
        }
        if roll_bps >= guard.config.sample_rate_bps {
            return false;
        }
        if guard.queue.len() >= guard.config.max_queue_events {
            let _ = guard.queue.pop_front();
            guard.dropped_events = guard.dropped_events.saturating_add(1);
        }
        guard.queue.push_back(event);
        true
    }

    /// Drains up to `50` queued events into a validated [`TelemetryBatchRequest`].
    ///
    /// Returns `Forbidden` (`"error.telemetry.disabled"`) when `opt_in == false`.
    pub fn drain_batch(&self) -> Result<Option<TelemetryBatchRequest>, TransportError> {
        let mut guard = self.state.lock().map_err(|_| {
            TransportError::new(CoreErrorCode::Internal, "telemetry collector lock poisoned")
        })?;
        if !guard.config.opt_in {
            return Err(telemetry_disabled_error());
        }
        if guard.queue.is_empty() {
            return Ok(None);
        }

        let count = guard.queue.len().min(MAX_TELEMETRY_BATCH_EVENTS);
        let events: Vec<TelemetryEvent> = guard.queue.drain(..count).collect();
        let batch = TelemetryBatchRequest {
            schema_version: TELEMETRY_SCHEMA_VERSION,
            sample_rate_bps: guard.config.sample_rate_bps,
            platform: guard.config.platform,
            app_version: guard.config.app_version.clone(),
            region_hint: guard.config.region_hint.clone(),
            transport_mode: guard.config.transport_mode,
            events,
        };
        batch.validate()?;
        Ok(Some(batch))
    }

    /// Flushes a single bounded batch (`<= 50` events) to `POST /api/v1/telemetry/client-events`.
    ///
    /// Re-queues unsent events (within memory cap) when the upload fails with a retryable error.
    pub async fn flush_to_http(
        &self,
        http: &HttpClient,
        now_ms: i64,
    ) -> Result<TelemetryIngestResponse, TransportError> {
        let Some(batch) = self.drain_batch()? else {
            return Ok(TelemetryIngestResponse {
                accepted_count: 0,
                dropped_count: 0,
            });
        };

        match http.submit_telemetry_batch(&batch).await {
            Ok(resp) => {
                if let Ok(mut guard) = self.state.lock() {
                    guard.last_flushed_at_ms = Some(now_ms);
                    guard.dropped_events = guard
                        .dropped_events
                        .saturating_add(u64::from(resp.dropped_count));
                }
                Ok(resp)
            }
            Err(err) => {
                if err.is_retryable() {
                    self.requeue_on_retryable_failure(batch.events);
                }
                Err(err)
            }
        }
    }

    fn requeue_on_retryable_failure(&self, events: Vec<TelemetryEvent>) {
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        if !guard.config.opt_in {
            return;
        }
        for event in events.into_iter().rev() {
            if guard.queue.len() >= guard.config.max_queue_events {
                guard.dropped_events = guard.dropped_events.saturating_add(1);
                continue;
            }
            guard.queue.push_front(event);
        }
    }
}

fn telemetry_disabled_error() -> TransportError {
    TransportError::with_hint(
        CoreErrorCode::Forbidden,
        "error.telemetry.disabled",
        "remote client telemetry is disabled (opt-in required)",
    )
    .with_retryable(false)
}
