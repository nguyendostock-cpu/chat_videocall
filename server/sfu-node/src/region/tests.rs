use crate::backend::SfuError;

use super::{RegionEndpoint, RegionHealthStatus, RegionMediaDirectory, RegionRoutingPolicy};

fn make_endpoint(code: &str, rtt_ms: u32, cpu_core_pct: u8, now: i64) -> RegionEndpoint {
    RegionEndpoint {
        region_code: code.to_owned(),
        display_name: format!("Region {code}"),
        sfu_signaling_endpoint: format!("wss://sfu-{code}.example.com/v1/ws"),
        turn_urls: vec![format!("turns:turn-{code}.example.com:443?transport=tcp")],
        priority_weight: 100,
        rtt_ms,
        health_status: RegionHealthStatus::Healthy,
        cpu_core_pct,
        active_rooms: 1,
        last_heartbeat_unix_secs: now,
        consecutive_failures: 0,
    }
}

#[test]
fn region_directory_selects_lowest_latency_under_70_cpu_and_avoids_overloaded_region() {
    // Arrange
    let now = 1_750_000_000_i64;
    let dir = RegionMediaDirectory::new(RegionRoutingPolicy::default()).unwrap();
    dir.upsert_region(make_endpoint("ap-southeast", 18, 75, now))
        .unwrap(); // CPU > 70% -> ineligible!
    dir.upsert_region(make_endpoint("eu-west", 120, 35, now))
        .unwrap();
    dir.upsert_region(make_endpoint("ap-east", 42, 40, now))
        .unwrap();

    // Act
    let auto_sel = dir.select_region(None, now + 5).unwrap();
    let pref_overloaded = dir.select_region(Some("ap-southeast"), now + 5).unwrap();

    // Assert
    assert_eq!(auto_sel.selected.region_code, "ap-east");
    assert!(auto_sel.failover_applied);
    assert_eq!(auto_sel.fallback_regions.len(), 1);
    assert_eq!(auto_sel.fallback_regions[0].region_code, "eu-west");

    assert_eq!(pref_overloaded.selected.region_code, "ap-east");
    assert!(pref_overloaded.failover_applied);
}

#[test]
fn region_directory_fails_over_within_30s_when_primary_misses_heartbeats_or_probes() {
    // Arrange
    let t0 = 1_750_000_000_i64;
    let dir = RegionMediaDirectory::new(RegionRoutingPolicy {
        local_region: "ap-southeast".to_owned(),
        max_sfu_cpu_pct: 70,
        failover_timeout_secs: 30,
        failure_threshold: 2,
    })
    .unwrap();
    dir.upsert_region(make_endpoint("ap-southeast", 15, 25, t0))
        .unwrap();
    dir.upsert_region(make_endpoint("eu-west", 110, 20, t0))
        .unwrap();

    // Act 1: primary healthy at t0 + 10s
    let healthy_pick = dir.select_region(Some("ap-southeast"), t0 + 10).unwrap();

    // Act 2: eu-west keeps heartbeating at t0 + 25s, ap-southeast goes silent -> timeout at t0 + 31s (<= 30s SLA!)
    dir.record_heartbeat("eu-west", 22, 2, 105, t0 + 25)
        .unwrap();
    let expired = dir.evaluate_health_timeouts(t0 + 31);
    let failover_pick = dir.select_region(Some("ap-southeast"), t0 + 31).unwrap();

    // Act 3: eu-west hits 2 healthcheck failures -> no healthy regions left -> 503
    let st1 = dir.record_healthcheck_failure("eu-west", t0 + 32).unwrap();
    let st2 = dir.record_healthcheck_failure("eu-west", t0 + 33).unwrap();
    let none_left = dir.select_region(None, t0 + 33);

    // Assert
    assert_eq!(healthy_pick.selected.region_code, "ap-southeast");
    assert!(!healthy_pick.failover_applied);
    assert_eq!(expired, vec!["ap-southeast".to_owned()]);
    assert_eq!(failover_pick.selected.region_code, "eu-west");
    assert!(failover_pick.failover_applied);
    assert_eq!(st1, RegionHealthStatus::Healthy);
    assert_eq!(st2, RegionHealthStatus::Unhealthy);
    assert!(matches!(
        none_left,
        Err(SfuError::BackendUnavailable { .. })
    ));
}
