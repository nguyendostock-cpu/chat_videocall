use std::collections::HashMap;

use super::{
    ClusterConfig, DEFAULT_CLUSTER_NODE_ID, DEFAULT_MAX_REPLICA_LAG_MS,
    DEFAULT_MEDIA_FAILOVER_TIMEOUT_SECS, DEFAULT_MEDIA_LOCAL_REGION, DEFAULT_MEDIA_MAX_SFU_CPU_PCT,
    DEFAULT_QUIC_ALPN_PROTOCOL, DEFAULT_QUIC_FALLBACK_DEADLINE_MS, DEFAULT_QUIC_IDLE_TIMEOUT_SECS,
    DEFAULT_QUIC_LISTEN_ADDR, DEFAULT_SINGLEFLIGHT_MAX_WAITERS, DEFAULT_SINGLEFLIGHT_TIMEOUT_MS,
    DEFAULT_TELEMETRY_MAX_BATCH_EVENTS, DEFAULT_TELEMETRY_QUEUE_CAPACITY,
    DEFAULT_TELEMETRY_RETENTION_DAYS, DEFAULT_WAL_ARCHIVE_INTERVAL_SECS, QuicConfig,
    RegionMediaConfig, ShardConfig, TelemetryConfig,
};

fn env_lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).trim().to_owned()))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    move |key: &str| map.get(key).cloned()
}

#[test]
fn cluster_and_shard_configs_default_safely() {
    // Arrange
    let empty = env_lookup(&[]);

    // Act
    let cluster = ClusterConfig::from_lookup(&empty).expect("cluster defaults valid");
    let shard = ShardConfig::from_lookup(&empty).expect("shard defaults valid");

    // Assert
    assert!(!cluster.enabled);
    assert_eq!(cluster.node_id, DEFAULT_CLUSTER_NODE_ID);
    assert_eq!(
        cluster.singleflight_max_waiters,
        DEFAULT_SINGLEFLIGHT_MAX_WAITERS
    );
    assert_eq!(
        cluster.singleflight_timeout_ms,
        DEFAULT_SINGLEFLIGHT_TIMEOUT_MS
    );
    assert!(!shard.sharding_enabled);
    assert_eq!(shard.default_shard_id, 0);
    assert!(shard.read_replica_urls.is_empty());
    assert_eq!(shard.max_replica_lag_ms, DEFAULT_MAX_REPLICA_LAG_MS);
    assert_eq!(
        shard.wal_archive_interval_secs,
        DEFAULT_WAL_ARCHIVE_INTERVAL_SECS
    );
}

#[test]
fn region_quic_and_telemetry_configs_default_safely() {
    // Arrange
    let empty = env_lookup(&[]);

    // Act
    let region = RegionMediaConfig::from_lookup(&empty).expect("region defaults valid");
    let quic = QuicConfig::from_lookup(&empty).expect("quic defaults valid");
    let telemetry = TelemetryConfig::from_lookup(&empty).expect("telemetry defaults valid");

    // Assert
    assert!(!region.multi_region_enabled);
    assert_eq!(region.local_region, DEFAULT_MEDIA_LOCAL_REGION);
    assert_eq!(
        region.failover_timeout_secs,
        DEFAULT_MEDIA_FAILOVER_TIMEOUT_SECS
    );
    assert_eq!(region.max_sfu_cpu_pct, DEFAULT_MEDIA_MAX_SFU_CPU_PCT);
    assert!(region.turn_ip_binding_enabled);
    assert!(!quic.enabled);
    assert_eq!(quic.listen_addr, DEFAULT_QUIC_LISTEN_ADDR);
    assert_eq!(quic.alpn_protocol, DEFAULT_QUIC_ALPN_PROTOCOL);
    assert_eq!(quic.idle_timeout_secs, DEFAULT_QUIC_IDLE_TIMEOUT_SECS);
    assert_eq!(quic.fallback_deadline_ms, DEFAULT_QUIC_FALLBACK_DEADLINE_MS);
    assert!(!telemetry.enabled);
    assert_eq!(
        telemetry.max_batch_events,
        DEFAULT_TELEMETRY_MAX_BATCH_EVENTS
    );
    assert_eq!(telemetry.queue_capacity, DEFAULT_TELEMETRY_QUEUE_CAPACITY);
    assert_eq!(telemetry.retention_days, DEFAULT_TELEMETRY_RETENTION_DAYS);
}

#[test]
fn cluster_and_shard_configs_parse_clamp_and_redact_secrets() {
    // Arrange
    let lookup = env_lookup(&[
        ("CLUSTER_ENABLED", "true"),
        ("CLUSTER_NODE_ID", "gw-ap-1"),
        ("CLUSTER_BROKER_LISTEN_ADDR", "127.0.0.1:7422"),
        ("CLUSTER_BROKER_PEERS", "127.0.0.1:7423, 127.0.0.1:7424"),
        (
            "CLUSTER_SHARED_SECRET",
            "CLUSTER_SUPER_SECRET_KEY_0123456789ABCDEF",
        ),
        ("CLUSTER_SINGLEFLIGHT_MAX_WAITERS", "99999"),
        ("SHARDING_ENABLED", "true"),
        ("SHARD_DEFAULT_ID", "2"),
        (
            "DB_READ_REPLICA_URLS",
            "postgres://ro:REPLICA_SECRET_A@10.0.0.2/db,postgres://ro:REPLICA_SECRET_B@10.0.0.3/db",
        ),
        ("WAL_ARCHIVE_INTERVAL_SECS", "1800"),
    ]);

    // Act
    let cluster = ClusterConfig::from_lookup(&lookup).expect("cluster valid");
    let shard = ShardConfig::from_lookup(&lookup).expect("shard valid");
    let cluster_dbg = format!("{cluster:?}");
    let shard_dbg = format!("{shard:?}");

    // Assert
    assert!(cluster.enabled);
    assert_eq!(
        cluster.broker_peers,
        vec!["127.0.0.1:7423", "127.0.0.1:7424"]
    );
    assert_eq!(cluster.singleflight_max_waiters, 8_192);
    assert!(!cluster_dbg.contains("CLUSTER_SUPER_SECRET_KEY_0123456789ABCDEF"));
    assert!(cluster_dbg.contains("[REDACTED]"));

    assert!(shard.sharding_enabled);
    assert_eq!(shard.default_shard_id, 2);
    assert_eq!(shard.read_replica_urls.len(), 2);
    assert_eq!(shard.wal_archive_interval_secs, 900);
    assert!(!shard_dbg.contains("REPLICA_SECRET_A"));
    assert!(!shard_dbg.contains("REPLICA_SECRET_B"));
    assert_eq!(shard_dbg.matches("[REDACTED]").count(), 2);
}

#[test]
fn region_quic_and_telemetry_configs_redact_secrets_and_reject_invalid_inputs() {
    // Arrange
    let valid_env = env_lookup(&[
        ("MEDIA_MULTI_REGION_ENABLED", "true"),
        ("MEDIA_LOCAL_REGION", "eu-west"),
        ("MEDIA_REGION_FAILOVER_TIMEOUT_SECS", "120"),
        ("TURN_IP_BINDING_SALT", "TURN_SALT_SECRET_VALUE"),
        ("QUIC_ENABLED", "true"),
        ("QUIC_TLS_CERT_PATH", "/etc/tls/fullchain.pem"),
        ("QUIC_TLS_KEY_PATH", "/etc/tls/SECRET_PRIVKEY.pem"),
        ("QUIC_FALLBACK_DEADLINE_MS", "5000"),
        ("TELEMETRY_ENABLED", "true"),
        ("TELEMETRY_MAX_BATCH_EVENTS", "200"),
        ("TELEMETRY_INGEST_SECRET", "TELEMETRY_SECRET_TOKEN"),
    ]);
    let bad_cluster = env_lookup(&[("CLUSTER_ENABLED", "true")]);
    let bad_shard = env_lookup(&[("SHARD_DEFAULT_ID", "-1")]);
    let bad_region = env_lookup(&[("MEDIA_LOCAL_REGION", "INVALID_REGION!")]);

    // Act
    let region = RegionMediaConfig::from_lookup(&valid_env).expect("region valid");
    let quic = QuicConfig::from_lookup(&valid_env).expect("quic valid");
    let telemetry = TelemetryConfig::from_lookup(&valid_env).expect("telemetry valid");
    let combined_dbg = format!("{region:?} {quic:?} {telemetry:?}");

    // Assert
    assert!(ClusterConfig::from_lookup(&bad_cluster).is_err());
    assert!(ShardConfig::from_lookup(&bad_shard).is_err());
    assert!(RegionMediaConfig::from_lookup(&bad_region).is_err());

    assert_eq!(region.local_region, "eu-west");
    assert_eq!(region.failover_timeout_secs, 30);
    assert_eq!(quic.fallback_deadline_ms, 2_000);
    assert_eq!(telemetry.max_batch_events, 50);
    assert!(!combined_dbg.contains("TURN_SALT_SECRET_VALUE"));
    assert!(!combined_dbg.contains("SECRET_PRIVKEY"));
    assert!(!combined_dbg.contains("TELEMETRY_SECRET_TOKEN"));
    assert_eq!(combined_dbg.matches("[REDACTED]").count(), 3);
}

#[test]
fn cluster_config_rejects_missing_short_or_placeholder_shared_secret() {
    // Arrange
    let missing_secret = env_lookup(&[
        ("CLUSTER_ENABLED", "true"),
        ("CLUSTER_BROKER_LISTEN_ADDR", "127.0.0.1:7422"),
    ]);
    let short_secret = env_lookup(&[
        ("CLUSTER_ENABLED", "true"),
        ("CLUSTER_BROKER_LISTEN_ADDR", "127.0.0.1:7422"),
        ("CLUSTER_SHARED_SECRET", "only-31-chars-short-secret-1234"),
    ]);
    let padded_short = env_lookup(&[
        ("CLUSTER_ENABLED", "true"),
        ("CLUSTER_BROKER_LISTEN_ADDR", "127.0.0.1:7422"),
        ("CLUSTER_SHARED_SECRET", "   too-short-after-trim   "),
    ]);
    let placeholder_upper = env_lookup(&[
        ("CLUSTER_ENABLED", "true"),
        ("CLUSTER_BROKER_LISTEN_ADDR", "127.0.0.1:7422"),
        (
            "CLUSTER_SHARED_SECRET",
            "CHANGE_ME_CLUSTER_SECRET_0123456789ABCDEF",
        ),
    ]);
    let placeholder_lower = env_lookup(&[
        ("CLUSTER_ENABLED", "true"),
        ("CLUSTER_BROKER_LISTEN_ADDR", "127.0.0.1:7422"),
        (
            "CLUSTER_SHARED_SECRET",
            "prefix_change_me_cluster_secret_0123456789",
        ),
    ]);
    let valid_secret = env_lookup(&[
        ("CLUSTER_ENABLED", "true"),
        ("CLUSTER_BROKER_LISTEN_ADDR", "127.0.0.1:7422"),
        ("CLUSTER_SHARED_SECRET", "a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p6"),
    ]);

    // Act & Assert
    assert!(ClusterConfig::from_lookup(&missing_secret).is_err());
    assert!(ClusterConfig::from_lookup(&short_secret).is_err());
    assert!(ClusterConfig::from_lookup(&padded_short).is_err());
    assert!(ClusterConfig::from_lookup(&placeholder_upper).is_err());
    assert!(ClusterConfig::from_lookup(&placeholder_lower).is_err());
    assert!(ClusterConfig::from_lookup(&valid_secret).is_ok());
}
