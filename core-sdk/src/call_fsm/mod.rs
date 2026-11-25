//! Client 1-1 P2P Call finite-state machine, Opus DTX/FEC/RED media profile, BWE Audio-First
//! fallback, ICE cache/restart recovery & stale push filtering (`WP-16`).

pub mod bwe_fallback;
mod command_fmt;
pub mod commands;
pub mod fsm;
pub mod ice_cache;
mod media_ops;
pub mod sdp_policy;
mod sfu_upgrade;
mod transitions;
pub mod types;

pub use bwe_fallback::{
    BweController, BweDecision, BweFallbackConfig, BweSample, FALLBACK_HOLD_MS,
    FALLBACK_MAX_PACKET_LOSS_PCT, FALLBACK_MIN_BANDWIDTH_KBPS, RECOVERY_HOLD_MS,
    RECOVERY_MAX_PACKET_LOSS_PCT, RECOVERY_MIN_BANDWIDTH_KBPS,
};
pub use commands::{CallCommand, CallEffect};
pub use fsm::{CallFsm, DEFAULT_RING_TIMEOUT_MS, local_wins_glare};
pub use ice_cache::{
    CALLKIT_ACCEPT_CLEANUP_TIMEOUT_MS, CachedIceConfig, ICE_CACHE_REFRESH_PERCENT,
    IceRecoveryTracker, IceServerCache, IceServerEntry, MEDIA_DISCONNECT_TIMEOUT_MS,
    NetworkRouteKind, STALE_INCOMING_CALL_MAX_AGE_MS, build_ice_restart_frame,
    is_stale_incoming_call,
};
pub use sdp_policy::{
    CallMediaProfile, OPUS_CHANNELS_MONO, OPUS_FALLBACK_MAX_KBPS, OPUS_FALLBACK_MIN_KBPS,
    OPUS_PTIME_MS, OPUS_RED_ENABLE_LOSS_PCT, OPUS_SILENCE_MAX_KBPS, OPUS_SPEECH_DEFAULT_KBPS,
    OPUS_SPEECH_MAX_KBPS, OPUS_SPEECH_MIN_KBPS, OpusAudioProfile, VIDEO_MAX_BITRATE_KBPS,
    VIDEO_MAX_FPS, VIDEO_MAX_HEIGHT_PX, VIDEO_MIN_BITRATE_KBPS, VIDEO_MIN_FPS, VIDEO_MIN_HEIGHT_PX,
    VideoCodec, VideoMediaProfile,
};
pub use types::{
    CallEndReason, CallFsmError, CallMediaKind, CallMediaState, CallSessionMeta, CallState,
};

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod recovery_tests;
#[cfg(test)]
#[path = "sfu_tests.rs"]
mod sfu_tests;
#[cfg(test)]
mod tests;
