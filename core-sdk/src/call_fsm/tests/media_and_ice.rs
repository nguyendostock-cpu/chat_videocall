//! Opus/video media policy, BWE Audio-First fallback, ICE cache/restart, stale push, and `CallKit` tests.

use chat_proto::v1::wire_payload;

use super::super::{
    BweController, BweDecision, BweSample, CALLKIT_ACCEPT_CLEANUP_TIMEOUT_MS, CallCommand,
    CallEffect, CallEndReason, CallFsm, CallFsmError, CallMediaProfile, CallState,
    IceRecoveryTracker, IceServerCache, IceServerEntry, MEDIA_DISCONNECT_TIMEOUT_MS,
    NetworkRouteKind, OPUS_CHANNELS_MONO, OPUS_PTIME_MS, OpusAudioProfile,
    STALE_INCOMING_CALL_MAX_AGE_MS, VideoCodec, VideoMediaProfile, is_stale_incoming_call,
};
use super::fixtures::{
    SECRET_CAND, SECRET_SDP, USER_HIGH, USER_LOW, establish_active_call, incoming_cmd,
};

#[test]
fn opus_policy_enforces_mono_20ms_dtx_fec_and_red_above_3pct() {
    // Arrange & Act
    let clean = OpusAudioProfile::for_network(0.5, false);
    let at_boundary = OpusAudioProfile::for_network(3.0, false);
    let lossy = OpusAudioProfile::for_network(3.1, false);
    let fallback = OpusAudioProfile::for_network(10.0, true);
    let fmtp = clean.to_sdp_fmtp();

    // Assert
    assert_eq!(
        (clean.channels, clean.ptime_ms),
        (OPUS_CHANNELS_MONO, OPUS_PTIME_MS)
    );
    assert!(clean.dtx && clean.inband_fec && !clean.red_enabled);
    assert!(!at_boundary.red_enabled);
    assert!(lossy.red_enabled);
    assert!((16..=32).contains(&clean.target_speech_bitrate_kbps));
    assert!(clean.max_silence_bitrate_kbps < 2);
    assert!(fmtp.contains("usedtx=1") && fmtp.contains("useinbandfec=1"));
    assert!((12..=16).contains(&fallback.target_speech_bitrate_kbps));
    assert!(fallback.red_enabled && fallback.audio_first_fallback);
}

#[test]
fn video_policy_prefers_vp9_with_h264_fallback_and_clamps_bounds() {
    // Arrange & Act
    let low = VideoMediaProfile::for_bandwidth(200, true);
    let high = VideoMediaProfile::for_bandwidth(1_500, true);
    let fallback_media = CallMediaProfile::evaluate(true, 100, 10.0, true, true);

    // Assert
    assert_eq!(low.preferred_codecs, [VideoCodec::Vp9, VideoCodec::H264]);
    assert_eq!(
        (
            low.target_height_px,
            low.target_fps,
            low.target_bitrate_kbps
        ),
        (360, 24, 250)
    );
    assert_eq!(
        (
            high.target_height_px,
            high.target_fps,
            high.target_bitrate_kbps
        ),
        (720, 30, 900)
    );
    assert!(fallback_media.video.is_none());
}

#[test]
fn bwe_fallback_enters_at_5s_and_recovers_at_10s() {
    // Arrange
    let mut bwe = BweController::default();
    let low = |t| BweSample {
        bandwidth_kbps: 140,
        packet_loss_pct: 1.0,
        rtt_ms: 80,
        timestamp_ms: t,
    };
    let good = |t| BweSample {
        bandwidth_kbps: 350,
        packet_loss_pct: 1.5,
        rtt_ms: 40,
        timestamp_ms: t,
    };

    // Act & Assert: degraded < 150 kbps holds 5_000 ms
    assert_eq!(bwe.evaluate(low(0)), BweDecision::NoChange);
    assert_eq!(bwe.evaluate(low(4_999)), BweDecision::NoChange);
    assert!(matches!(
        bwe.evaluate(low(5_000)),
        BweDecision::EnterAudioFirst { .. }
    ));
    assert!(bwe.is_audio_first_active() && !bwe.should_send_video());

    // Act & Assert: healthy >= 300 kbps & loss < 3% holds 10_000 ms
    assert_eq!(bwe.evaluate(good(10_000)), BweDecision::NoChange);
    assert_eq!(bwe.evaluate(good(19_999)), BweDecision::NoChange);
    assert!(matches!(
        bwe.evaluate(good(20_000)),
        BweDecision::ResumeVideo { .. }
    ));
    assert!(!bwe.is_audio_first_active() && bwe.should_send_video());
}

#[test]
fn bwe_fallback_triggers_on_packet_loss_and_respects_user_camera_muted() {
    // Arrange
    let mut bwe = BweController::default();
    let lossy = |t| BweSample {
        bandwidth_kbps: 500,
        packet_loss_pct: 8.5,
        rtt_ms: 50,
        timestamp_ms: t,
    };
    let good = |t| BweSample {
        bandwidth_kbps: 600,
        packet_loss_pct: 0.5,
        rtt_ms: 30,
        timestamp_ms: t,
    };

    // Act
    let _ = bwe.evaluate(lossy(0));
    let entered = bwe.evaluate(lossy(5_000));
    bwe.set_user_camera_muted(true);
    let _ = bwe.evaluate(good(10_000));
    let suppressed = bwe.evaluate(good(30_000));

    // Assert
    assert!(matches!(entered, BweDecision::EnterAudioFirst { .. }));
    assert_eq!(suppressed, BweDecision::NoChange);
    assert!(!bwe.should_send_video());
}

#[test]
fn ice_cache_refreshes_at_80_percent_ttl_and_redacts_debug() {
    // Arrange
    let mut cache = IceServerCache::new();
    assert!(cache.needs_refresh(1_000));
    let entry = IceServerEntry {
        urls: vec!["turns:turn.example.com:443?transport=tcp".to_owned()],
        username: Some("1700043200:user-1".to_owned()),
        credential: Some("hmac-secret-cred".to_owned()),
    };

    // Act: 100s TTL -> refresh at +80_000 ms, expire at +100_000 ms
    cache.store(vec![entry], 100, 10_000);
    let dbg = format!("{cache:?}");

    // Assert
    assert!(!cache.needs_refresh(89_999));
    assert!(cache.needs_refresh(90_000));
    assert!(cache.get_valid(90_000).is_some());
    assert!(cache.is_expired(110_000));
    assert!(!dbg.contains("hmac-secret-cred") && !dbg.contains("1700043200:user-1"));
}

#[test]
fn network_handover_emits_ice_restart_and_closes_network_lost_after_20s() {
    // Arrange
    let mut fsm = establish_active_call("call-net");
    let seeded = fsm
        .handle(CallCommand::NetworkChanged {
            call_id: "call-net".to_owned(),
            route: NetworkRouteKind::Wifi,
            sdp_offer: None,
            now_ms: 2_100,
        })
        .expect("seed wifi");
    assert!(seeded.is_empty());

    // Act: Wi-Fi -> Cellular emits CallIceRestart
    let handover = fsm
        .handle(CallCommand::NetworkChanged {
            call_id: "call-net".to_owned(),
            route: NetworkRouteKind::Cellular,
            sdp_offer: Some("v=0 ice-restart-offer".to_owned()),
            now_ms: 10_000,
        })
        .expect("switch cellular");
    let at_20s = fsm
        .handle(CallCommand::Tick {
            now_ms: 10_000 + MEDIA_DISCONNECT_TIMEOUT_MS,
        })
        .expect("tick 20s");
    let after_20s = fsm
        .handle(CallCommand::Tick {
            now_ms: 10_000 + MEDIA_DISCONNECT_TIMEOUT_MS + 1,
        })
        .expect("tick > 20s");

    // Assert
    assert!(handover.iter().any(|e| matches!(
        e,
        CallEffect::SendSignal(p) if matches!(p.body, Some(wire_payload::Body::CallIceRestart(_)))
    )));
    assert!(at_20s.is_empty());
    assert_eq!(fsm.state(), CallState::Ended);
    assert_eq!(
        fsm.session().expect("s").end_reason,
        Some(CallEndReason::NetworkLost)
    );
    assert!(after_20s.iter().any(|e| matches!(
        e,
        CallEffect::SendSignal(p) if matches!(p.body, Some(wire_payload::Body::CallHangup(ref h)) if h.reason == "NETWORK_LOST")
    )));
}

#[test]
fn stale_incoming_push_drops_above_45s_and_debug_is_zero_pii() {
    // Arrange
    assert!(!is_stale_incoming_call(
        1_000,
        1_000 + STALE_INCOMING_CALL_MAX_AGE_MS
    ));
    assert!(is_stale_incoming_call(
        1_000,
        1_000 + STALE_INCOMING_CALL_MAX_AGE_MS + 1
    ));
    let mut fsm = CallFsm::new();
    let cmd = incoming_cmd("call-stale", "conv-1", USER_LOW, USER_HIGH, 1_000, 46_001);
    let cand = CallCommand::SendIceCandidate {
        call_id: "call-stale".to_owned(),
        candidate: SECRET_CAND.to_owned(),
        sdp_mid: "0".to_owned(),
        sdp_mline_index: 0,
    };

    // Act
    let cmd_dbg = format!("{cmd:?}");
    let cand_dbg = format!("{cand:?}");
    let eff = fsm.handle(cmd).expect("stale drop");

    // Assert
    assert_eq!(fsm.state(), CallState::Idle);
    assert!(matches!(
        eff[0],
        CallEffect::StaleIncomingDropped { age_ms: 45_001, .. }
    ));
    assert!(!cmd_dbg.contains("203.0.113.42") && !cmd_dbg.contains("supersecretpwd"));
    assert!(!cand_dbg.contains("198.51.100.77"));
}

#[test]
fn callkit_10s_cleanup_fires_when_media_fails_after_accept() {
    // Arrange
    let mut fsm = CallFsm::new();
    let in_eff = fsm
        .handle(incoming_cmd(
            "call-ck", "conv-1", USER_LOW, USER_HIGH, 50_000, 51_000,
        ))
        .expect("incoming");
    assert!(!format!("{in_eff:?}").contains("supersecretpwd"));

    // Act
    let _ = fsm
        .handle(CallCommand::AcceptIncoming {
            call_id: "call-ck".to_owned(),
            sdp_answer: SECRET_SDP.to_owned(),
            now_ms: 52_000,
        })
        .expect("accept");
    let before = fsm
        .handle(CallCommand::Tick {
            now_ms: 52_000 + CALLKIT_ACCEPT_CLEANUP_TIMEOUT_MS - 1,
        })
        .expect("tick 9999");
    let at_10s = fsm
        .handle(CallCommand::Tick {
            now_ms: 52_000 + CALLKIT_ACCEPT_CLEANUP_TIMEOUT_MS,
        })
        .expect("tick 10000");

    // Assert
    assert!(before.is_empty());
    assert_eq!(fsm.state(), CallState::Ended);
    assert!(at_10s.iter().any(|e| matches!(
        e,
        CallEffect::CleanupCallKit {
            reason: CallEndReason::CallKitAcceptTimeout,
            ..
        }
    )));
    assert_eq!(
        fsm.handle(CallCommand::SendIceCandidate {
            call_id: "call-ck".to_owned(),
            candidate: SECRET_CAND.to_owned(),
            sdp_mid: "0".to_owned(),
            sdp_mline_index: 0,
        }),
        Err(CallFsmError::InvalidTransition {
            from: CallState::Ended,
            action: "send_ice_candidate"
        })
    );

    let mut tracker = IceRecoveryTracker::new();
    tracker.on_callkit_accepted(1_000);
    assert!(!tracker.is_callkit_accept_timed_out(10_999));
    assert!(tracker.is_callkit_accept_timed_out(11_000));
}
