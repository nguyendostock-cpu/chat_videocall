//! Unit tests for `WeChat` Mars Smart Heartbeat (`45s..300s` -> `30s`, `US-045` AC#2–#3).

use std::time::Duration;

use crate::transport::WsLifecycleState;

use super::{
    MARS_INITIAL_PROBE_SECS, MARS_MAX_INTERVAL_SECS, MARS_MAX_TRACKED_PROFILES,
    MARS_SAFE_FALLBACK_SECS, SmartHeartbeatAction, SmartHeartbeatConfig, SmartHeartbeatEngine,
    SmartHeartbeatPhase, SmartHeartbeatTracker,
};

#[test]
fn mars_smart_heartbeat_learns_from_45s_up_to_300s_on_stable_network() {
    // Arrange
    let cfg = SmartHeartbeatConfig::default().normalized();
    let tracker = SmartHeartbeatTracker::new(cfg, "wifi:home");

    // Act
    assert_eq!(
        tracker.current_interval(),
        Duration::from_secs(MARS_INITIAL_PROBE_SECS)
    );
    let mut learned = vec![tracker.current_interval().as_secs()];
    for _ in 0..8 {
        learned.push(tracker.record_probe_success().as_secs());
    }
    let snap = tracker.active_snapshot();

    // Assert
    assert_eq!(learned, vec![45, 75, 105, 150, 210, 270, 300, 300, 300]);
    assert_eq!(
        snap.current_interval,
        Duration::from_secs(MARS_MAX_INTERVAL_SECS)
    );
    assert_eq!(snap.phase, SmartHeartbeatPhase::Stable);
}

#[test]
fn mars_smart_heartbeat_drops_immediately_to_30s_on_probe_failure_and_caps_nat_ceiling() {
    // Arrange
    let cfg = SmartHeartbeatConfig::default().normalized();
    let tracker = SmartHeartbeatTracker::new(cfg, "cellular:4g");
    assert_eq!(tracker.record_probe_success(), Duration::from_secs(75));
    assert_eq!(tracker.record_probe_success(), Duration::from_secs(105));

    // Act: probe fails at 105s -> immediate drop to safe 30s
    let dropped = tracker.record_probe_failure();
    let after_fail = tracker.active_snapshot();
    // Re-learning climbs 30s -> 45s -> 75s and stops below proven broken 105s ceiling
    let step1 = tracker.record_probe_success();
    let step2 = tracker.record_probe_success();
    let step3 = tracker.record_probe_success();
    let stabilized = tracker.active_snapshot();

    // Assert
    assert_eq!(dropped, Duration::from_secs(MARS_SAFE_FALLBACK_SECS));
    assert_eq!(after_fail.phase, SmartHeartbeatPhase::SafeRecovery);
    assert_eq!(after_fail.failed_ceiling, Some(Duration::from_secs(105)));
    assert_eq!(step1, Duration::from_secs(45));
    assert_eq!(step2, Duration::from_secs(75));
    assert_eq!(step3, Duration::from_secs(75));
    assert_eq!(stabilized.phase, SmartHeartbeatPhase::Stable);
}

#[test]
fn mars_smart_heartbeat_resets_to_30s_and_relearns_on_network_profile_switch() {
    // Arrange
    let cfg = SmartHeartbeatConfig::default().normalized();
    let tracker = SmartHeartbeatTracker::new(cfg, "wifi:home");
    for _ in 0..6 {
        let _ = tracker.record_probe_success();
    }
    assert_eq!(tracker.current_interval(), Duration::from_secs(300));

    // Act: switch from 300s home Wi-Fi to public Wi-Fi -> immediate 30s safe cadence
    let switched = tracker.on_network_profile_changed("wifi:cafe-public");
    let snap = tracker.active_snapshot();
    let next_after_pong = tracker.record_probe_success();

    // Assert
    assert_eq!(switched, Duration::from_secs(MARS_SAFE_FALLBACK_SECS));
    assert_eq!(snap.profile_key, "wifi:cafe-public");
    assert_eq!(snap.phase, SmartHeartbeatPhase::SafeRecovery);
    assert_eq!(snap.failed_ceiling, None);
    assert_eq!(next_after_pong, Duration::from_secs(45));
}

#[test]
fn mars_smart_heartbeat_tracker_bounds_profile_cache_memory() {
    // Arrange
    let tracker = SmartHeartbeatTracker::new(SmartHeartbeatConfig::default(), "wifi:0");

    // Act
    for idx in 1..=(MARS_MAX_TRACKED_PROFILES + 20) {
        let _ = tracker.on_network_profile_changed(&format!("wifi:{idx}"));
    }

    // Assert
    assert!(tracker.tracked_profile_count() <= MARS_MAX_TRACKED_PROFILES);
}

#[test]
fn mars_engine_piggybacks_traffic_probes_and_honors_background_zero_timer_shutdown() {
    // Arrange
    let cfg = SmartHeartbeatConfig::default().normalized();
    let mut engine = SmartHeartbeatEngine::new(
        Duration::from_secs(MARS_INITIAL_PROBE_SECS),
        cfg,
        "wifi:office",
        0,
    );

    // Act 1: outbound data resets idle timer (piggybacking)
    engine.on_data_sent(20_000);
    assert_eq!(
        engine.poll(45_000),
        SmartHeartbeatAction::WaitUntil {
            deadline_ms: 65_000
        }
    );

    // Act 2: idle triggers Ping at 65s, Pong at 65.2s promotes 45s -> 75s
    assert_eq!(
        engine.poll(65_000),
        SmartHeartbeatAction::SendPing { seq: 1 }
    );
    assert_eq!(engine.on_pong_received(65_200), Duration::from_secs(75));

    // Act 3: network switch drops immediately to 30s
    assert_eq!(
        engine.on_network_profile_changed("cellular:5g", 70_000),
        Duration::from_secs(30)
    );
    assert_eq!(
        engine.poll(100_000),
        SmartHeartbeatAction::SendPing { seq: 2 }
    );
    assert_eq!(
        engine.poll(105_000),
        SmartHeartbeatAction::ProbeFailedTimeout {
            next_interval: Duration::from_secs(30)
        }
    );

    // Act 4: Background with active call stays alive (does not shut down); ending call shuts down after 20s grace
    engine.on_data_received(106_000);
    engine.set_lifecycle(WsLifecycleState::Background, true, 106_000);
    assert!(matches!(
        engine.poll(130_000),
        SmartHeartbeatAction::WaitUntil { .. }
    ));
    engine.set_lifecycle(WsLifecycleState::Background, false, 130_000);
    assert_eq!(
        engine.poll(150_000),
        SmartHeartbeatAction::ShutdownBackground
    );
}
