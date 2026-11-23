//! VP9/AV1 SVC layer selection, Active Speaker scoring, and independent BWE skeleton (`ADR-009`).

use uuid::Uuid;

use crate::backend::SfuLayerSelection;

/// Maximum VP9/AV1 spatial layer index (`0..=2`).
pub const MAX_SPATIAL_LAYER: u8 = 2;
/// Maximum VP9/AV1 temporal layer index (`0..=2`).
pub const MAX_TEMPORAL_LAYER: u8 = 2;
/// Maximum concurrent Active Speakers prioritized in `ACTIVE_SPEAKERS` (`US-027`).
pub const MAX_ACTIVE_SPEAKERS: usize = 4;

/// Named quality tiers mapped to SVC spatial/temporal coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SvcLayerTier {
    AudioOnly,
    Low180p,
    Medium360p,
    High720p,
}

impl SvcLayerTier {
    /// Converts a quality tier into clamped SVC `(spatial, temporal)` coordinates.
    #[must_use]
    pub const fn to_layer_selection(self) -> SfuLayerSelection {
        match self {
            Self::AudioOnly | Self::Low180p => SfuLayerSelection::clamped(0, 1),
            Self::Medium360p => SfuLayerSelection::clamped(1, 2),
            Self::High720p => SfuLayerSelection::clamped(MAX_SPATIAL_LAYER, MAX_TEMPORAL_LAYER),
        }
    }
}

/// Visibility state of a subscribed consumer tile on the receiver device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewportVisibility {
    Visible,
    Offscreen,
    AppMinimized,
}

/// Video producer source kind guiding SVC vs detail screen-share prioritization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SfuTrackSourceKind {
    Camera,
    ScreenShare,
}

/// Audio-level score extracted from RFC 8285/6464 header extensions for Active Speaker election.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveSpeakerScore {
    pub user_id: Uuid,
    pub audio_level_dbov: u8,
    pub voice_activity: bool,
    pub last_active_ms: i64,
}

/// Per-subscriber viewport & BWE inputs used to compute independent layer downscaling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubscriberBweBudget {
    pub estimated_downlink_kbps: u32,
    pub visibility: ViewportVisibility,
    pub track_kind: SfuTrackSourceKind,
    pub is_active_speaker: bool,
}
