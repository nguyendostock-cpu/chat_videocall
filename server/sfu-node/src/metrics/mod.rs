//! `OpenMetrics` instrumentation constants and snapshot helpers for `chat-sfu-node` (`WP-22`).

use metrics::gauge;

/// Gauge tracking currently allocated SFU rooms.
pub const METRIC_SFU_ACTIVE_ROOMS: &str = "sfu_active_rooms";
/// Gauge tracking currently joined SFU participants across all rooms.
pub const METRIC_SFU_ACTIVE_PARTICIPANTS: &str = "sfu_active_participants";
/// Gauge tracking currently paused video consumers (viewport/minimized).
pub const METRIC_SFU_PAUSED_CONSUMERS: &str = "sfu_paused_consumers";
/// Gauge tracking live SFU media worker count.
pub const METRIC_SFU_ACTIVE_WORKERS: &str = "sfu_active_workers";
/// Counter tracking SRTP packets forwarded without decryption.
pub const METRIC_SFU_FORWARDED_PACKETS_TOTAL: &str = "sfu_forwarded_packets_total";
/// Counter tracking packets dropped due to BWE/paused consumers or malformed headers.
pub const METRIC_SFU_DROPPED_PACKETS_TOTAL: &str = "sfu_dropped_packets_total";
/// Counter tracking SFU worker restarts triggering `ReconnectMedia`.
pub const METRIC_SFU_WORKER_RESTARTS_TOTAL: &str = "sfu_worker_restarts_total";

/// Point-in-time metrics snapshot exported by the SFU backend.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SfuMetricsSnapshot {
    pub active_rooms: usize,
    pub active_participants: usize,
    pub paused_consumers: usize,
    pub active_workers: usize,
    pub forwarded_packets: u64,
    pub dropped_packets: u64,
}

impl SfuMetricsSnapshot {
    /// Emits current room, participant, paused-consumer, and worker gauges to `metrics`.
    pub fn record_gauges(self) {
        #[allow(clippy::cast_precision_loss)]
        {
            gauge!(METRIC_SFU_ACTIVE_ROOMS).set(self.active_rooms as f64);
            gauge!(METRIC_SFU_ACTIVE_PARTICIPANTS).set(self.active_participants as f64);
            gauge!(METRIC_SFU_PAUSED_CONSUMERS).set(self.paused_consumers as f64);
            gauge!(METRIC_SFU_ACTIVE_WORKERS).set(self.active_workers as f64);
        }
    }
}
