//! Pure Functional Core for QUIC-to-WSS Happy-Eyeballs fallback policy (`<= 2.000 ms`, `US-045`).

use crate::telemetry::TelemetryTransportMode;

/// Hard ceiling for QUIC-to-WSS automatic fallback (`<= 2.000 ms`, `US-045` AC#1).
pub const DEFAULT_QUIC_FALLBACK_DEADLINE_MS: u64 = 2_000;
/// Default QUIC head-start window before starting parallel WSS fallback race (`650 ms`).
pub const DEFAULT_QUIC_HEAD_START_MS: u64 = 650;

/// Active transport mode matching `TransportDiagnosticsDto` & `telemetry_client_events`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransportMode {
    Quic,
    WssFallback,
    WssOnly,
}

impl TransportMode {
    /// Canonical wire string (`"QUIC"`, `"WSS_FALLBACK"`, `"WSS_ONLY"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Quic => "QUIC",
            Self::WssFallback => "WSS_FALLBACK",
            Self::WssOnly => "WSS_ONLY",
        }
    }

    /// Converts directly to the Zero-PII telemetry transport mode tag.
    #[must_use]
    pub const fn to_telemetry_mode(self) -> TelemetryTransportMode {
        match self {
            Self::Quic => TelemetryTransportMode::Quic,
            Self::WssFallback => TelemetryTransportMode::WssFallback,
            Self::WssOnly => TelemetryTransportMode::WssOnly,
        }
    }
}

/// Lifecycle state of an individual QUIC or WSS connection attempt during fallback racing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransportAttemptStatus {
    Pending,
    Ready,
    Failed,
}

/// Clock-injected snapshot of an in-flight QUIC/WSS connection race.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RaceAttemptState {
    pub quic: TransportAttemptStatus,
    pub wss: TransportAttemptStatus,
    pub elapsed_ms: u64,
}

/// Deterministic decision emitted by [`FallbackRacePolicy::evaluate_at`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackRaceAction {
    WaitForQuicOnly,
    StartParallelWssFallback,
    SelectQuic,
    SelectWssFallback { elapsed_ms: u64 },
    FailDeadlineExceeded,
}

/// Pure, clock-injectable QUIC vs WSS Happy-Eyeballs race policy (`Functional Core`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FallbackRacePolicy {
    pub total_deadline_ms: u64,
    pub quic_head_start_ms: u64,
}

impl Default for FallbackRacePolicy {
    fn default() -> Self {
        Self {
            total_deadline_ms: DEFAULT_QUIC_FALLBACK_DEADLINE_MS,
            quic_head_start_ms: DEFAULT_QUIC_HEAD_START_MS,
        }
    }
}

impl FallbackRacePolicy {
    /// Normalizes the policy so total fallback deadline never exceeds `2.000 ms`.
    #[must_use]
    pub fn normalized(self) -> Self {
        let total = self
            .total_deadline_ms
            .clamp(200, DEFAULT_QUIC_FALLBACK_DEADLINE_MS);
        let head_start = self
            .quic_head_start_ms
            .clamp(50, total.saturating_mul(2) / 3);
        Self {
            total_deadline_ms: total,
            quic_head_start_ms: head_start,
        }
    }

    /// Evaluates the next deterministic action at `state.elapsed_ms`.
    #[must_use]
    pub const fn evaluate_at(&self, state: RaceAttemptState) -> FallbackRaceAction {
        if matches!(state.quic, TransportAttemptStatus::Ready) {
            return FallbackRaceAction::SelectQuic;
        }
        if matches!(state.wss, TransportAttemptStatus::Ready) {
            return FallbackRaceAction::SelectWssFallback {
                elapsed_ms: state.elapsed_ms,
            };
        }
        if state.elapsed_ms >= self.total_deadline_ms
            || (matches!(state.quic, TransportAttemptStatus::Failed)
                && matches!(state.wss, TransportAttemptStatus::Failed))
        {
            return FallbackRaceAction::FailDeadlineExceeded;
        }
        if matches!(state.quic, TransportAttemptStatus::Failed)
            || state.elapsed_ms >= self.quic_head_start_ms
        {
            return FallbackRaceAction::StartParallelWssFallback;
        }
        FallbackRaceAction::WaitForQuicOnly
    }
}

/// Connection diagnostics emitted alongside [`super::ActiveTransportHandle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportConnectDiagnostics {
    pub mode: TransportMode,
    pub quic_fallback_ms: Option<u64>,
    pub used_zero_rtt: bool,
    pub fallback_reason: Option<String>,
}
