use uuid::Uuid;

use crate::backend::SfuLayerSelection;

use super::{
    ActiveSpeakerScore, ActiveSpeakerTracker, MAX_ACTIVE_SPEAKERS, SCREEN_SHARE_CONTENT_HINT,
    SfuTrackSourceKind, SubscriberBweBudget, SubscriberViewportInput, SvcLayerTier,
    ViewportVisibility, apply_requested_layer_cap, compute_subscriber_svc_decision,
    elect_top_active_speakers, recompute_room_svc_decisions,
};

#[test]
fn active_speaker_election_picks_top_four_loudest_and_ignores_stale_or_silent() {
    // Arrange
    let now = 50_000_i64;
    let users: Vec<Uuid> = (0..7).map(|_| Uuid::now_v7()).collect();
    let scores = vec![
        ActiveSpeakerScore {
            user_id: users[0],
            audio_level_dbov: 42,
            voice_activity: true,
            last_active_ms: now - 100,
        },
        ActiveSpeakerScore {
            user_id: users[1],
            audio_level_dbov: 8, // Loudest
            voice_activity: true,
            last_active_ms: now - 400,
        },
        ActiveSpeakerScore {
            user_id: users[2],
            audio_level_dbov: 25,
            voice_activity: true,
            last_active_ms: now - 200,
        },
        ActiveSpeakerScore {
            user_id: users[3],
            audio_level_dbov: 5, // Silent flag must exclude
            voice_activity: false,
            last_active_ms: now - 50,
        },
        ActiveSpeakerScore {
            user_id: users[4],
            audio_level_dbov: 3, // Stale past 3000ms must exclude
            voice_activity: true,
            last_active_ms: now - 4_500,
        },
        ActiveSpeakerScore {
            user_id: users[5],
            audio_level_dbov: 15,
            voice_activity: true,
            last_active_ms: now - 300,
        },
        ActiveSpeakerScore {
            user_id: users[6],
            audio_level_dbov: 31,
            voice_activity: true,
            last_active_ms: now - 150,
        },
    ];

    // Act
    let elected = elect_top_active_speakers(&scores, now, 3_000);

    // Assert
    assert_eq!(elected.len(), MAX_ACTIVE_SPEAKERS);
    let ids: Vec<Uuid> = elected.iter().map(|s| s.user_id).collect();
    assert_eq!(ids, vec![users[1], users[5], users[2], users[6]]);
}

#[test]
fn active_speaker_tracker_retains_recent_speaker_across_brief_unvoiced_packet() {
    let mut tracker = ActiveSpeakerTracker::new(3_000);
    let u1 = Uuid::now_v7();
    tracker.observe_audio_level(u1, 18, true, 1_000);
    tracker.observe_audio_level(u1, 127, false, 1_200);

    assert!(tracker.is_active_speaker(u1, 2_500));
    assert!(!tracker.is_active_speaker(u1, 5_000));
    tracker.remove_peer(u1);
    assert!(tracker.elect(2_500).is_empty());
}

#[test]
fn independent_bwe_keeps_seven_healthy_peers_at_high720p_when_one_peer_degrades() {
    // Arrange
    let speaker_id = Uuid::now_v7();
    let active_speakers = vec![ActiveSpeakerScore {
        user_id: speaker_id,
        audio_level_dbov: 12,
        voice_activity: true,
        last_active_ms: 10_000,
    }];
    let weak_consumer = Uuid::now_v7();
    let mut subs = vec![SubscriberViewportInput {
        subscriber_id: Uuid::now_v7(),
        consumer_id: weak_consumer,
        producer_user_id: speaker_id,
        estimated_downlink_kbps: 150,
        visibility: ViewportVisibility::Visible,
        track_kind: SfuTrackSourceKind::Camera,
        requested_layers: None,
    }];
    let mut healthy_consumers = Vec::new();
    for _ in 0..7 {
        let cid = Uuid::now_v7();
        healthy_consumers.push(cid);
        subs.push(SubscriberViewportInput {
            subscriber_id: Uuid::now_v7(),
            consumer_id: cid,
            producer_user_id: speaker_id,
            estimated_downlink_kbps: 1_500,
            visibility: ViewportVisibility::Visible,
            track_kind: SfuTrackSourceKind::Camera,
            requested_layers: None,
        });
    }

    // Act
    let decisions = recompute_room_svc_decisions(&subs, &active_speakers);

    // Assert
    let weak = decisions
        .iter()
        .find(|(id, _)| *id == weak_consumer)
        .expect("weak consumer decision")
        .1;
    assert_eq!(weak.tier, SvcLayerTier::Low180p);
    assert!(!weak.pause_video);
    assert!(weak.keep_audio);

    for cid in healthy_consumers {
        let healthy = decisions
            .iter()
            .find(|(id, _)| *id == cid)
            .expect("healthy consumer decision")
            .1;
        assert_eq!(healthy.tier, SvcLayerTier::High720p);
        assert_eq!(healthy.layers, SfuLayerSelection::clamped(2, 2));
        assert!(!healthy.pause_video);
        assert!(healthy.keep_audio);
    }
}

#[test]
fn offscreen_and_minimized_pause_video_while_keeping_opus_audio() {
    for visibility in [
        ViewportVisibility::Offscreen,
        ViewportVisibility::AppMinimized,
    ] {
        let decision = compute_subscriber_svc_decision(SubscriberBweBudget {
            estimated_downlink_kbps: 1_500,
            visibility,
            track_kind: SfuTrackSourceKind::Camera,
            is_active_speaker: true,
        });
        assert_eq!(decision.tier, SvcLayerTier::AudioOnly);
        assert!(decision.pause_video);
        assert!(decision.keep_audio);
    }
}

#[test]
fn screen_share_prioritizes_detail_and_clamps_to_requested_layer_cap() {
    let screen_decision = compute_subscriber_svc_decision(SubscriberBweBudget {
        estimated_downlink_kbps: 500,
        visibility: ViewportVisibility::Visible,
        track_kind: SfuTrackSourceKind::ScreenShare,
        is_active_speaker: false,
    });
    assert_eq!(screen_decision.content_hint, SCREEN_SHARE_CONTENT_HINT);
    assert_eq!(screen_decision.tier, SvcLayerTier::High720p);
    assert!(!screen_decision.pause_video);

    let small_camera = compute_subscriber_svc_decision(SubscriberBweBudget {
        estimated_downlink_kbps: 1_500,
        visibility: ViewportVisibility::Visible,
        track_kind: SfuTrackSourceKind::Camera,
        is_active_speaker: false,
    });
    assert_eq!(small_camera.tier, SvcLayerTier::Low180p);

    let capped = apply_requested_layer_cap(screen_decision, SfuLayerSelection::clamped(1, 1));
    assert_eq!(capped.tier, SvcLayerTier::Medium360p);
    assert_eq!(capped.layers, SfuLayerSelection::clamped(1, 1));
}
