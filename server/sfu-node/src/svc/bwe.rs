//! Independent per-subscriber SVC layer selection & BWE adaptation (`US-027`, `US-028`).

use uuid::Uuid;

use crate::backend::SfuLayerSelection;

use super::{
    ActiveSpeakerScore, SfuTrackSourceKind, SubscriberBweBudget, SvcLayerTier, ViewportVisibility,
};

/// Required `contentHint` for crisp text/code legibility during screen sharing (`US-028`).
pub const SCREEN_SHARE_CONTENT_HINT: &str = "detail";
const CAMERA_CONTENT_HINT: &str = "motion";

/// Output layer decision computed independently for a single consumer subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubscriberLayerDecision {
    pub tier: SvcLayerTier,
    pub layers: SfuLayerSelection,
    pub pause_video: bool,
    pub keep_audio: bool,
    pub content_hint: &'static str,
    pub target_bitrate_kbps: u32,
}

/// Room-wide subscription descriptor used to recompute per-consumer SVC tiers independently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubscriberViewportInput {
    pub subscriber_id: Uuid,
    pub consumer_id: Uuid,
    pub producer_user_id: Uuid,
    pub estimated_downlink_kbps: u32,
    pub visibility: ViewportVisibility,
    pub track_kind: SfuTrackSourceKind,
    pub requested_layers: Option<SfuLayerSelection>,
}

/// Computes an independent SVC/BWE decision for a single subscriber without degrading others.
///
/// - `Offscreen` or `AppMinimized` pauses video immediately while keeping Opus audio active.
/// - `ScreenShare` prioritizes `content_hint = "detail"` and higher spatial tiers at lower BWE.
/// - `Camera` routes small non-speaker grid tiles to `Low180p` and prioritizes Active Speakers.
#[must_use]
pub const fn compute_subscriber_svc_decision(
    budget: SubscriberBweBudget,
) -> SubscriberLayerDecision {
    let content_hint = match budget.track_kind {
        SfuTrackSourceKind::ScreenShare => SCREEN_SHARE_CONTENT_HINT,
        SfuTrackSourceKind::Camera => CAMERA_CONTENT_HINT,
    };

    if !matches!(budget.visibility, ViewportVisibility::Visible) {
        return SubscriberLayerDecision {
            tier: SvcLayerTier::AudioOnly,
            layers: SvcLayerTier::AudioOnly.to_layer_selection(),
            pause_video: true,
            keep_audio: true,
            content_hint,
            target_bitrate_kbps: 32,
        };
    }

    match budget.track_kind {
        SfuTrackSourceKind::ScreenShare => decide_screen_share_tier(budget.estimated_downlink_kbps),
        SfuTrackSourceKind::Camera => {
            decide_camera_tier(budget.estimated_downlink_kbps, budget.is_active_speaker)
        }
    }
}

/// Clamps a BWE decision by an explicit client `SET_LAYERS` ceiling without exceeding BWE.
#[must_use]
pub const fn apply_requested_layer_cap(
    decision: SubscriberLayerDecision,
    requested: SfuLayerSelection,
) -> SubscriberLayerDecision {
    if decision.pause_video {
        return decision;
    }
    let clamped_req = SfuLayerSelection::clamped(requested.spatial, requested.temporal);
    let spatial = if clamped_req.spatial < decision.layers.spatial {
        clamped_req.spatial
    } else {
        decision.layers.spatial
    };
    let temporal = if clamped_req.temporal < decision.layers.temporal {
        clamped_req.temporal
    } else {
        decision.layers.temporal
    };
    let tier = match spatial {
        0 => SvcLayerTier::Low180p,
        1 => SvcLayerTier::Medium360p,
        _ => SvcLayerTier::High720p,
    };
    SubscriberLayerDecision {
        tier,
        layers: SfuLayerSelection::clamped(spatial, temporal),
        ..decision
    }
}

/// Recomputes independent layer decisions for all consumers in a room against Top-4 speakers.
#[must_use]
pub fn recompute_room_svc_decisions(
    subscriptions: &[SubscriberViewportInput],
    active_speakers: &[ActiveSpeakerScore],
) -> Vec<(Uuid, SubscriberLayerDecision)> {
    subscriptions
        .iter()
        .map(|sub| {
            let is_speaker = active_speakers
                .iter()
                .any(|s| s.user_id == sub.producer_user_id);
            let mut decision = compute_subscriber_svc_decision(SubscriberBweBudget {
                estimated_downlink_kbps: sub.estimated_downlink_kbps,
                visibility: sub.visibility,
                track_kind: sub.track_kind,
                is_active_speaker: is_speaker,
            });
            if let Some(req) = sub.requested_layers {
                decision = apply_requested_layer_cap(decision, req);
            }
            (sub.consumer_id, decision)
        })
        .collect()
}

const fn decide_screen_share_tier(downlink_kbps: u32) -> SubscriberLayerDecision {
    let (tier, pause_video, bitrate) = if downlink_kbps < 100 {
        (SvcLayerTier::AudioOnly, true, 32)
    } else if downlink_kbps < 200 {
        (SvcLayerTier::Low180p, false, 200)
    } else if downlink_kbps < 450 {
        (SvcLayerTier::Medium360p, false, 400)
    } else {
        (SvcLayerTier::High720p, false, 800)
    };
    SubscriberLayerDecision {
        tier,
        layers: tier.to_layer_selection(),
        pause_video,
        keep_audio: true,
        content_hint: SCREEN_SHARE_CONTENT_HINT,
        target_bitrate_kbps: bitrate,
    }
}

const fn decide_camera_tier(
    downlink_kbps: u32,
    is_active_speaker: bool,
) -> SubscriberLayerDecision {
    let (tier, pause_video, bitrate) = if downlink_kbps < 120 {
        (SvcLayerTier::AudioOnly, true, 32)
    } else if downlink_kbps < 350 || !is_active_speaker {
        (SvcLayerTier::Low180p, false, 180)
    } else if downlink_kbps < 800 {
        (SvcLayerTier::Medium360p, false, 450)
    } else {
        (SvcLayerTier::High720p, false, 1_000)
    };
    SubscriberLayerDecision {
        tier,
        layers: tier.to_layer_selection(),
        pause_video,
        keep_audio: true,
        content_hint: CAMERA_CONTENT_HINT,
        target_bitrate_kbps: bitrate,
    }
}
