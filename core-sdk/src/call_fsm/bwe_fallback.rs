//! Bandwidth Estimation (BWE) Audio-First Fallback controller (`US-019`).
//!
//! Pure deterministic state machine (0% system clock / I/O):
//! - Switches to Audio-First (`Opus 12..16 kbps + FEC/RED`, pauses outbound video) when
//!   `bandwidth_kbps < 150` OR `packet_loss_pct > 8.0` continuously for `>= 5_000 ms`.
//! - Automatically resumes video when `bandwidth_kbps >= 300` AND `packet_loss_pct < 3.0`
//!   continuously for `>= 10_000 ms`, UNLESS the user explicitly muted their camera
//!   (`user_camera_muted == true`).

use super::sdp_policy::OpusAudioProfile;

/// Bandwidth threshold below which degraded fallback timer starts (`< 150 kbps`, `US-019`).
pub const FALLBACK_MIN_BANDWIDTH_KBPS: u32 = 150;
/// Packet loss threshold above which degraded fallback timer starts (`> 8.0%`, `US-019`).
pub const FALLBACK_MAX_PACKET_LOSS_PCT: f32 = 8.0;
/// Continuous degraded duration before switching to Audio-First (`>= 5_000 ms`, `US-019`).
pub const FALLBACK_HOLD_MS: i64 = 5_000;

/// Bandwidth threshold required for video recovery (`>= 300 kbps`, `US-019`).
pub const RECOVERY_MIN_BANDWIDTH_KBPS: u32 = 300;
/// Packet loss threshold required for video recovery (`< 3.0%`, `US-019`).
pub const RECOVERY_MAX_PACKET_LOSS_PCT: f32 = 3.0;
/// Continuous healthy duration before automatically resuming video (`>= 10_000 ms`, `US-019`).
pub const RECOVERY_HOLD_MS: i64 = 10_000;

/// Instantaneous WebRTC BWE / RTCP transport telemetry sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BweSample {
    pub bandwidth_kbps: u32,
    pub packet_loss_pct: f32,
    pub rtt_ms: u32,
    pub timestamp_ms: i64,
}

/// Configurable thresholds for [`BweController`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BweFallbackConfig {
    pub fallback_bandwidth_kbps: u32,
    pub fallback_packet_loss_pct: f32,
    pub fallback_hold_ms: i64,
    pub recovery_bandwidth_kbps: u32,
    pub recovery_packet_loss_pct: f32,
    pub recovery_hold_ms: i64,
}

impl Default for BweFallbackConfig {
    fn default() -> Self {
        Self {
            fallback_bandwidth_kbps: FALLBACK_MIN_BANDWIDTH_KBPS,
            fallback_packet_loss_pct: FALLBACK_MAX_PACKET_LOSS_PCT,
            fallback_hold_ms: FALLBACK_HOLD_MS,
            recovery_bandwidth_kbps: RECOVERY_MIN_BANDWIDTH_KBPS,
            recovery_packet_loss_pct: RECOVERY_MAX_PACKET_LOSS_PCT,
            recovery_hold_ms: RECOVERY_HOLD_MS,
        }
    }
}

/// Action returned by [`BweController::evaluate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BweDecision {
    /// No transition occurred; keep current media mode.
    NoChange,
    /// Network degraded continuously for `>= 5_000 ms`: pause video & lock Opus `12..=16 kbps + FEC/RED`.
    EnterAudioFirst { audio_profile: OpusAudioProfile },
    /// Network recovered continuously for `>= 10_000 ms` and user did not mute camera: resume video.
    ResumeVideo { audio_profile: OpusAudioProfile },
}

/// Pure hysteresis controller driving Audio-First fallback and video recovery (`US-019`).
#[derive(Debug, Clone, PartialEq)]
pub struct BweController {
    config: BweFallbackConfig,
    audio_first_active: bool,
    user_camera_muted: bool,
    degraded_since_ms: Option<i64>,
    recovered_since_ms: Option<i64>,
}

impl Default for BweController {
    fn default() -> Self {
        Self::new(BweFallbackConfig::default())
    }
}

impl BweController {
    /// Creates a new BWE fallback controller in normal video-capable mode.
    #[must_use]
    pub const fn new(config: BweFallbackConfig) -> Self {
        Self {
            config,
            audio_first_active: false,
            user_camera_muted: false,
            degraded_since_ms: None,
            recovered_since_ms: None,
        }
    }

    /// Updates whether the user manually disabled their camera (`US-019` recovery guard).
    pub const fn set_user_camera_muted(&mut self, muted: bool) {
        self.user_camera_muted = muted;
        if muted {
            self.recovered_since_ms = None;
        }
    }

    /// Returns whether Audio-First fallback mode is currently active.
    #[must_use]
    pub const fn is_audio_first_active(&self) -> bool {
        self.audio_first_active
    }

    /// Returns whether the user explicitly muted their camera.
    #[must_use]
    pub const fn is_user_camera_muted(&self) -> bool {
        self.user_camera_muted
    }

    /// Returns `true` only when neither Audio-First fallback nor manual camera mute is active.
    #[must_use]
    pub const fn should_send_video(&self) -> bool {
        !self.audio_first_active && !self.user_camera_muted
    }

    /// Resets fallback timers and state for a fresh call session.
    pub const fn reset(&mut self) {
        self.audio_first_active = false;
        self.user_camera_muted = false;
        self.degraded_since_ms = None;
        self.recovered_since_ms = None;
    }

    /// Evaluates a BWE telemetry sample and returns any Audio-First / video recovery transition.
    pub fn evaluate(&mut self, sample: BweSample) -> BweDecision {
        if !self.audio_first_active {
            return self.evaluate_degradation(sample);
        }
        self.evaluate_recovery(sample)
    }

    fn evaluate_degradation(&mut self, sample: BweSample) -> BweDecision {
        let is_degraded = sample.bandwidth_kbps < self.config.fallback_bandwidth_kbps
            || sample.packet_loss_pct > self.config.fallback_packet_loss_pct;
        if !is_degraded {
            self.degraded_since_ms = None;
            return BweDecision::NoChange;
        }

        let since = *self.degraded_since_ms.get_or_insert(sample.timestamp_ms);
        if sample.timestamp_ms.saturating_sub(since) >= self.config.fallback_hold_ms {
            self.audio_first_active = true;
            self.degraded_since_ms = None;
            self.recovered_since_ms = None;
            return BweDecision::EnterAudioFirst {
                audio_profile: OpusAudioProfile::for_network(sample.packet_loss_pct, true),
            };
        }
        BweDecision::NoChange
    }

    fn evaluate_recovery(&mut self, sample: BweSample) -> BweDecision {
        if self.user_camera_muted {
            self.recovered_since_ms = None;
            return BweDecision::NoChange;
        }
        let is_healthy = sample.bandwidth_kbps >= self.config.recovery_bandwidth_kbps
            && sample.packet_loss_pct < self.config.recovery_packet_loss_pct;
        if !is_healthy {
            self.recovered_since_ms = None;
            return BweDecision::NoChange;
        }

        let since = *self.recovered_since_ms.get_or_insert(sample.timestamp_ms);
        if sample.timestamp_ms.saturating_sub(since) >= self.config.recovery_hold_ms {
            self.audio_first_active = false;
            self.degraded_since_ms = None;
            self.recovered_since_ms = None;
            return BweDecision::ResumeVideo {
                audio_profile: OpusAudioProfile::for_network(sample.packet_loss_pct, false),
            };
        }
        BweDecision::NoChange
    }
}
