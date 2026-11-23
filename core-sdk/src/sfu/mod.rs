//! Client-side SFU session, Make-Before-Break P2P-to-SFU, Viewport SVC, and Screen Share
//! modules (`ADR-009`, `US-025`..`US-029`, `WP-22` -> `WP-25`).

pub mod screen_share;
pub mod session;
pub mod session_types;
pub mod viewport;
pub mod viewport_types;

pub use screen_share::{
    ScreenShareBlockReason, ScreenShareCloseReason, ScreenShareEffect, ScreenShareEncodingConfig,
    ScreenShareSource, ScreenShareState, ScreenShareStateMachine,
};
pub use session::SfuSessionManager;
pub use session_types::{
    DirectSfuJoinInput, MAX_CALL_JOIN_TOKEN_TTL_SECS, MIN_SFU_PARTICIPANTS,
    MakeBeforeBreakUpgradeInput, P2P_UPGRADE_INVITE_TIMEOUT_MS, RECONNECT_MEDIA_MAX_JITTER_MS,
    SfuControlActionKind, SfuEndReason, SfuMediaTrackKind, SfuParticipant, SfuRemoteProducer,
    SfuSessionEffect, SfuSessionPhase,
};
pub use viewport::ViewportController;
pub use viewport_types::{
    RemoteMediaStream, UplinkBandwidthPlan, ViewportControlAction, ViewportPlanSnapshot,
    ViewportTrackKind,
};

const SCREEN_SHARE_DOWNLINK_KBPS_CAP: u32 = 750;

/// Default viewport scroll/swipe debounce interval (`250 ms` within `200..=300 ms`, `US-027`).
pub const DEFAULT_VIEWPORT_DEBOUNCE_MS: u64 = 250;
/// Minimum supported viewport debounce interval (`200 ms`).
pub const MIN_VIEWPORT_DEBOUNCE_MS: u64 = 200;
/// Maximum supported viewport debounce interval (`300 ms`).
pub const MAX_VIEWPORT_DEBOUNCE_MS: u64 = 300;
/// Maximum simultaneously subscribed video tiles on mobile viewports (`US-027`).
pub const MAX_VISIBLE_TILES_MOBILE: usize = 4;
/// Maximum simultaneously subscribed video tiles on desktop viewports (`US-027`).
pub const MAX_VISIBLE_TILES_DESKTOP: usize = 9;
/// Hard ceiling on SFU room participants (`US-025`).
pub const MAX_SFU_PARTICIPANTS: usize = 16;
/// Maximum concurrent Active Speakers prioritized for higher SVC layers (`US-027`).
pub const MAX_ACTIVE_SPEAKER_PRIORITY: usize = 4;
/// Maximum group call uplink bandwidth budget in kbps (`1.2 Mbps`, `US-027`).
pub const SFU_MAX_UPLOAD_KBPS: u32 = 1_200;
/// Maximum group call downlink bandwidth budget in kbps (`1.5 Mbps`, `US-027`).
pub const SFU_MAX_DOWNLOAD_KBPS: u32 = 1_500;
/// Maximum audio interruption allowed during Make-Before-Break P2P-to-SFU upgrade (`1.5s`).
pub const MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS: u64 = 1_500;
/// Maximum media renegotiation deadline on `RECONNECT_MEDIA` (`5s`, `US-025`).
pub const RECONNECT_MEDIA_DEADLINE_MS: u64 = 5_000;
/// Required WebRTC track `contentHint` for screen sharing (`US-028`).
pub const SCREEN_SHARE_CONTENT_HINT: &str = "detail";
/// Minimum screen share frame rate (`5 fps`).
pub const SCREEN_SHARE_MIN_FPS: u8 = 5;
/// Maximum screen share frame rate (`15 fps`).
pub const SCREEN_SHARE_MAX_FPS: u8 = 15;
/// Minimum screen share target bitrate in kbps (`200 kbps`).
pub const SCREEN_SHARE_MIN_BITRATE_KBPS: u32 = 200;
/// Maximum screen share target bitrate in kbps (`800 kbps`).
pub const SCREEN_SHARE_MAX_BITRATE_KBPS: u32 = 800;

/// Device form-factor profile governing viewport tile limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SfuViewportProfile {
    Mobile,
    Desktop,
}

impl SfuViewportProfile {
    /// Maximum active video tiles subscribed simultaneously for this viewport profile.
    #[must_use]
    pub const fn max_visible_tiles(self) -> usize {
        match self {
            Self::Mobile => MAX_VISIBLE_TILES_MOBILE,
            Self::Desktop => MAX_VISIBLE_TILES_DESKTOP,
        }
    }
}

/// Group call bandwidth and viewport subscription budget (`US-027`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SfuBandwidthBudget {
    pub max_upload_kbps: u32,
    pub max_download_kbps: u32,
    pub viewport_debounce_ms: u64,
    pub max_visible_tiles: usize,
}

impl SfuBandwidthBudget {
    /// Builds the canonical Phase 3 bandwidth and viewport budget for `profile`.
    #[must_use]
    pub const fn for_profile(profile: SfuViewportProfile) -> Self {
        Self {
            max_upload_kbps: SFU_MAX_UPLOAD_KBPS,
            max_download_kbps: SFU_MAX_DOWNLOAD_KBPS,
            viewport_debounce_ms: DEFAULT_VIEWPORT_DEBOUNCE_MS,
            max_visible_tiles: profile.max_visible_tiles(),
        }
    }
}

/// Screen share encoding constraints enforced across all 5 OSes (`US-028`, `US-029`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenShareProfile {
    pub content_hint: String,
    pub min_fps: u8,
    pub max_fps: u8,
    pub min_bitrate_kbps: u32,
    pub max_bitrate_kbps: u32,
}

impl Default for ScreenShareProfile {
    fn default() -> Self {
        Self {
            content_hint: SCREEN_SHARE_CONTENT_HINT.to_owned(),
            min_fps: SCREEN_SHARE_MIN_FPS,
            max_fps: SCREEN_SHARE_MAX_FPS,
            min_bitrate_kbps: SCREEN_SHARE_MIN_BITRATE_KBPS,
            max_bitrate_kbps: SCREEN_SHARE_MAX_BITRATE_KBPS,
        }
    }
}

/// Desired SVC layer tier computed by the client viewport controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SvcLayerPreference {
    AudioOnly,
    Low180p,
    Medium360p,
    High720p,
}

/// Session metadata returned when upgrading or joining an SFU room (token omitted from logs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SfuSessionDescriptor {
    pub room_id: String,
    pub signaling_endpoint: String,
    pub can_publish: bool,
    pub can_screen_share: bool,
    pub expires_in_secs: u64,
}

/// Debounced viewport visibility snapshot emitted toward `WP-25` SFU controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewportSubscriptionUpdate {
    pub room_id: String,
    pub visible_producer_ids: Vec<String>,
    pub active_speaker_ids: Vec<String>,
    pub is_app_minimized: bool,
    pub debounce_ms: u64,
}

#[cfg(test)]
mod tests;
