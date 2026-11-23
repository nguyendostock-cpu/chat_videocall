//! Unit tests for `call_fsm`: 1-1 P2P transitions, Glare tie-breaker, Opus DTX/FEC/RED,
//! BWE Audio-First fallback, ICE cache refresh, Wi-Fi <-> Cellular ICE restart, `20s`
//! `NETWORK_LOST`, `10s` `CallKit` cleanup, `45s` stale push drop, and Zero-PII `Debug`.

use chat_proto::v1::wire_payload;

use super::{
    BweController, BweDecision, BweSample, CALLKIT_ACCEPT_CLEANUP_TIMEOUT_MS, CallCommand,
    CallEffect, CallEndReason, CallFsm, CallFsmError, CallMediaKind, CallMediaProfile, CallState,
    IceRecoveryTracker, IceServerCache, IceServerEntry, MEDIA_DISCONNECT_TIMEOUT_MS,
    NetworkRouteKind, OPUS_CHANNELS_MONO, OPUS_PTIME_MS, OpusAudioProfile,
    STALE_INCOMING_CALL_MAX_AGE_MS, VideoCodec, VideoMediaProfile, is_stale_incoming_call,
    local_wins_glare,
};

const USER_LOW: &str = "00000000-0000-7000-8000-000000000001";
const USER_HIGH: &str = "ffffffff-ffff-7fff-8fff-ffffffffffff";
const SECRET_SDP: &str = "v=0\r\no=- 12345 2 IN IP4 203.0.113.42\r\na=ice-pwd:supersecretpwd";
const SECRET_CAND: &str = "candidate:1 1 UDP 2122252543 198.51.100.77 54321 typ srflx";

fn start_outgoing_cmd(
    call_id: &str,
    conv_id: &str,
    local_uid: &str,
    remote_uid: &str,
    kind: CallMediaKind,
    now_ms: i64,
) -> CallCommand {
    CallCommand::StartOutgoing {
        call_id: call_id.to_owned(),
        conversation_id: conv_id.to_owned(),
        local_user_id: local_uid.to_owned(),
        local_device_id: "dev-a".to_owned(),
        remote_user_id: remote_uid.to_owned(),
        media_kind: kind,
        sdp_offer: SECRET_SDP.to_owned(),
        now_ms,
    }
}

fn incoming_cmd(
    call_id: &str,
    conv_id: &str,
    local_uid: &str,
    caller_uid: &str,
    created_at_ms: i64,
    now_ms: i64,
) -> CallCommand {
    CallCommand::ReceiveIncomingInvite {
        call_id: call_id.to_owned(),
        conversation_id: conv_id.to_owned(),
        local_user_id: local_uid.to_owned(),
        local_device_id: "dev-b".to_owned(),
        caller_user_id: caller_uid.to_owned(),
        media_kind: CallMediaKind::Audio,
        sdp_offer: SECRET_SDP.to_owned(),
        created_at_ms,
        now_ms,
    }
}

fn establish_active_call(call_id: &str) -> CallFsm {
    let mut fsm = CallFsm::new();
    let _ = fsm
        .handle(start_outgoing_cmd(
            call_id,
            "conv-1",
            USER_LOW,
            USER_HIGH,
            CallMediaKind::Video,
            1_000,
        ))
        .expect("start");
    let _ = fsm
        .handle(CallCommand::ReceiveAnswer {
            call_id: call_id.to_owned(),
            callee_device_id: "dev-b".to_owned(),
            sdp_answer: "v=0 answer".to_owned(),
            now_ms: 1_500,
        })
        .expect("answer");
    let _ = fsm
        .handle(CallCommand::MediaConnected {
            call_id: call_id.to_owned(),
            now_ms: 2_000,
        })
        .expect("connected");
    fsm
}

#[test]
fn fsm_transitions_idle_to_active_reconnecting_and_ended() {
    // Arrange & Act
    let mut fsm = establish_active_call("call-1");
    assert_eq!(fsm.state(), CallState::Active);
    assert_eq!(fsm.session().expect("meta").connected_at_ms, Some(2_000));

    fsm.handle(CallCommand::MediaDisconnected {
        call_id: "call-1".to_owned(),
        now_ms: 5_000,
    })
    .expect("disconnected");
    assert_eq!(fsm.state(), CallState::Reconnecting);

    fsm.handle(CallCommand::MediaConnected {
        call_id: "call-1".to_owned(),
        now_ms: 8_000,
    })
    .expect("reconnected");
    assert_eq!(fsm.state(), CallState::Active);

    let end_eff = fsm
        .handle(CallCommand::Hangup {
            call_id: "call-1".to_owned(),
            reason: CallEndReason::Normal,
            now_ms: 12_000,
        })
        .expect("hangup");

    // Assert
    assert_eq!(fsm.state(), CallState::Ended);
    assert!(!fsm.has_active_call());
    assert!(end_eff.iter().any(|e| matches!(
        e,
        CallEffect::CleanupCallKit {
            reason: CallEndReason::Normal,
            ..
        }
    )));
}

#[test]
fn glare_tie_breaker_local_wins_when_local_uuid_is_lower() {
    // Arrange
    assert!(local_wins_glare(USER_LOW, USER_HIGH));
    assert!(!local_wins_glare(USER_HIGH, USER_LOW));
    assert!(local_wins_glare(&USER_LOW.to_uppercase(), USER_HIGH));
    let mut fsm = CallFsm::new();
    let _ = fsm
        .handle(start_outgoing_cmd(
            "call-local",
            "conv-g",
            USER_LOW,
            USER_HIGH,
            CallMediaKind::Audio,
            1_000,
        ))
        .expect("start");

    // Act
    let effects = fsm
        .handle(incoming_cmd(
            "call-remote",
            "conv-g",
            USER_LOW,
            USER_HIGH,
            1_100,
            1_200,
        ))
        .expect("glare");

    // Assert
    assert_eq!(fsm.state(), CallState::OutgoingRinging);
    assert_eq!(fsm.session().expect("s").call_id, "call-local");
    assert!(matches!(
        effects[0],
        CallEffect::GlareResolved {
            local_wins: true,
            ..
        }
    ));
}

#[test]
fn glare_tie_breaker_local_yields_when_remote_uuid_is_lower() {
    // Arrange
    let mut fsm = CallFsm::new();
    let _ = fsm
        .handle(start_outgoing_cmd(
            "call-local-2",
            "conv-g",
            USER_HIGH,
            USER_LOW,
            CallMediaKind::Audio,
            1_000,
        ))
        .expect("start");

    // Act
    let effects = fsm
        .handle(incoming_cmd(
            "call-remote-win",
            "conv-g",
            USER_HIGH,
            USER_LOW,
            1_100,
            1_200,
        ))
        .expect("glare");

    // Assert
    assert_eq!(fsm.state(), CallState::IncomingRinging);
    assert_eq!(fsm.session().expect("s").call_id, "call-remote-win");
    assert!(matches!(
        effects[0],
        CallEffect::GlareResolved {
            local_wins: false,
            ..
        }
    ));
}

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

#[test]
fn receive_answered_elsewhere_ignores_same_local_device_and_ends_for_other_device() {
    // Arrange
    let mut winning_fsm = CallFsm::new();
    let _ = winning_fsm
        .handle(incoming_cmd(
            "call-ae-1",
            "conv-1",
            USER_LOW,
            USER_HIGH,
            1_000,
            1_100,
        ))
        .expect("incoming");
    let _ = winning_fsm
        .handle(CallCommand::AcceptIncoming {
            call_id: "call-ae-1".to_owned(),
            sdp_answer: SECRET_SDP.to_owned(),
            now_ms: 1_200,
        })
        .expect("accept");

    let mut losing_fsm = CallFsm::new();
    let _ = losing_fsm
        .handle(incoming_cmd(
            "call-ae-1",
            "conv-1",
            USER_LOW,
            USER_HIGH,
            1_000,
            1_100,
        ))
        .expect("incoming losing");

    // Act
    let ignored_eff = winning_fsm
        .handle(CallCommand::ReceiveAnsweredElsewhere {
            call_id: "call-ae-1".to_owned(),
            winning_device_id: "dev-b".to_owned(),
            now_ms: 1_250,
        })
        .expect("same device ignored");
    let ended_eff = losing_fsm
        .handle(CallCommand::ReceiveAnsweredElsewhere {
            call_id: "call-ae-1".to_owned(),
            winning_device_id: "dev-other".to_owned(),
            now_ms: 1_250,
        })
        .expect("other device ended");

    // Assert
    assert!(ignored_eff.is_empty());
    assert_eq!(winning_fsm.state(), CallState::Connecting);
    assert_eq!(winning_fsm.session().expect("s").end_reason, None);

    assert_eq!(losing_fsm.state(), CallState::Ended);
    assert_eq!(
        losing_fsm.session().expect("s").end_reason,
        Some(CallEndReason::AnsweredElsewhere)
    );
    assert!(ended_eff.iter().any(|e| matches!(
        e,
        CallEffect::CleanupCallKit {
            reason: CallEndReason::AnsweredElsewhere,
            ..
        }
    )));
}

#[test]
fn update_remote_user_id_replaces_peer_placeholder_only() {
    // Arrange
    let mut fsm = CallFsm::new();
    let _ = fsm
        .handle(incoming_cmd(
            "call-push-1",
            "conv-1",
            USER_LOW,
            "peer",
            1_000,
            1_100,
        ))
        .expect("incoming push");

    // Act
    fsm.update_remote_user_id_if_placeholder("call-push-1", USER_HIGH);
    fsm.update_remote_user_id_if_placeholder("call-push-1", "other-user-ignored");

    // Assert
    assert_eq!(fsm.session().expect("s").remote_user_id, USER_HIGH);
}
