use std::collections::HashMap;

use uuid::Uuid;

use super::{
    DEFAULT_SHARD_ID, ReadReplicaSelector, ReadTarget, SHARD_HASH_RING_MAX, ShardRange,
    ShardRouter, ShardStatus, conversation_hash_slot,
};

#[test]
fn shard_router_consistent_hashing_is_deterministic_and_balanced_across_4_shards() {
    // Arrange
    let router = ShardRouter::uniform(4).unwrap();
    let sample_id = Uuid::parse_str("019a0c8b-4f10-7b2a-8c3d-5f6a7b8c9d0e").unwrap();

    // Act
    let slot_1 = conversation_hash_slot(sample_id);
    let slot_2 = conversation_hash_slot(sample_id);
    let shard_1 = router.shard_id_for(sample_id);
    let shard_2 = router.shard_id_for(sample_id);

    let mut counts: HashMap<i16, usize> = HashMap::new();
    for _ in 0..4_000 {
        let sid = router.shard_id_for(Uuid::new_v4());
        *counts.entry(sid).or_insert(0) += 1;
    }

    // Assert
    assert_eq!(slot_1, slot_2);
    assert_eq!(shard_1, shard_2);
    assert_eq!(counts.len(), 4);
    for shard_id in 0..4_i16 {
        let count = counts.get(&shard_id).copied().unwrap_or(0);
        assert!(
            (750..=1_250).contains(&count),
            "shard {shard_id} distribution skewed: {count}"
        );
    }
}

#[test]
fn shard_router_rejects_gaps_overlaps_and_negative_shard_ids() {
    // Arrange
    let gap = vec![
        ShardRange {
            shard_id: 0,
            hash_range_start: 0,
            hash_range_end: 10_000,
            primary_dsn_key: "s0".to_owned(),
            replica_dsn_keys: Vec::new(),
            status: ShardStatus::Active,
        },
        ShardRange {
            shard_id: 1,
            hash_range_start: 10_002,
            hash_range_end: SHARD_HASH_RING_MAX,
            primary_dsn_key: "s1".to_owned(),
            replica_dsn_keys: Vec::new(),
            status: ShardStatus::Active,
        },
    ];
    let negative = vec![ShardRange {
        shard_id: -1,
        hash_range_start: 0,
        hash_range_end: SHARD_HASH_RING_MAX,
        primary_dsn_key: "s0".to_owned(),
        replica_dsn_keys: Vec::new(),
        status: ShardStatus::Active,
    }];

    // Act & Assert
    assert!(ShardRouter::from_ranges(Vec::new()).is_err());
    assert!(ShardRouter::from_ranges(gap).is_err());
    assert!(ShardRouter::from_ranges(negative).is_err());
    assert_eq!(
        ShardRouter::single_node_default().shard_id_for(Uuid::now_v7()),
        DEFAULT_SHARD_ID
    );
}

#[test]
fn read_replica_selector_round_robins_healthy_replicas_and_falls_back_on_lag_or_errors() {
    // Arrange
    let now = 100_000_i64;
    let selector = ReadReplicaSelector::new(
        "shard_0_primary",
        vec!["replica_a".to_owned(), "replica_b".to_owned()],
        2_000,
        now,
    );

    // Act 1: both healthy -> round-robin
    let first = selector.select_read_target(now + 1_000);
    let second = selector.select_read_target(now + 1_000);

    // Act 2: replica_a lags above 2000ms -> only replica_b selected
    selector.report_health("replica_a", true, 3_500, now + 2_000);
    let while_a_lagging = selector.select_read_target(now + 2_000);

    // Act 3: replica_b hits failure threshold -> smooth fallback to primary
    selector.record_query_failure("replica_b", now + 3_000);
    selector.record_query_failure("replica_b", now + 3_100);
    let fallback_primary = selector.select_read_target(now + 3_200);

    // Act 4: replica_a recovers within lag -> resumes replica reads
    selector.record_query_success("replica_a", 120, now + 4_000);
    let recovered = selector.select_read_target(now + 4_100);

    // Assert
    assert!(first.is_replica());
    assert!(second.is_replica());
    assert_ne!(first.dsn_key(), second.dsn_key());
    assert_eq!(
        while_a_lagging,
        ReadTarget::Replica {
            dsn_key: "replica_b".to_owned(),
            lag_ms: 0
        }
    );
    assert_eq!(
        fallback_primary,
        ReadTarget::Primary {
            dsn_key: "shard_0_primary".to_owned(),
            fallback_reason: Some("no_healthy_within_lag_replica".to_owned()),
        }
    );
    assert_eq!(
        recovered,
        ReadTarget::Replica {
            dsn_key: "replica_a".to_owned(),
            lag_ms: 120
        }
    );
}

#[test]
fn read_replica_selector_falls_back_to_primary_when_health_probe_is_stale() {
    // Arrange
    let selector = ReadReplicaSelector::new("primary", vec!["replica_1".to_owned()], 2_000, 1_000)
        .with_stale_health_ms(10_000);

    // Act
    let fresh = selector.select_read_target(5_000);
    let stale = selector.select_read_target(12_000);

    // Assert
    assert!(fresh.is_replica());
    assert!(!stale.is_replica());
    assert_eq!(stale.dsn_key(), "primary");
}
