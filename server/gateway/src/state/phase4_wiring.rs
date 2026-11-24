//! Phase 4 wiring: `ClusterBroker`, `SingleflightCoalescer`, `ShardRouter`, `ReadReplicaSelector`,
//! `RegionMediaDirectory`, `E2eeState`, `TelemetryState`, and `OpenMetrics` registration (`WP-37`).

use std::net::SocketAddr;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use metrics::{counter, describe_counter, describe_gauge, describe_histogram, gauge};
use sqlx::PgPool;
use tokio::sync::mpsc;
use tracing::warn;

use chat_common::clock::Clock;
use chat_common::config::{ClusterConfig, RegionMediaConfig, ShardConfig};
use chat_common::error::AppError;
use chat_common::storage::{LocalFsStorage, ObjectStorage, S3PresignedStorage};
use chat_sfu_node::region::{
    METRIC_REGION_FAILOVER_TOTAL, RegionMediaDirectory, RegionRoutingPolicy,
};
use chat_sync_engine::broker::{
    ClusterBroker, ClusterBrokerConfig, DEFAULT_TOPIC_CAPACITY, InProcessBroker, MessageBroker,
};
use chat_sync_engine::coalescer::{
    DEFAULT_SINGLEFLIGHT_MAX_KEYS, METRIC_SINGLEFLIGHT_COALESCED_TOTAL, RoomReadKey,
    SingleflightCoalescer, SingleflightConfig,
};
use chat_sync_engine::sharding::{ReadReplicaSelector, ShardRouter};

use crate::admin_socket::AdminClusterRuntime;
use crate::modules::calls::load_media_region_endpoints;
use crate::modules::conversations::ConversationDetailDto;
use crate::modules::e2ee::{E2eeState, PgE2eeRepository};
use crate::modules::probes::{LiveClusterBrokerProbe, load_cluster_shard_ranges};
use crate::modules::telemetry::{NormalizedTelemetryRow, TelemetryState};
use crate::quic::{METRIC_QUIC_ACTIVE_CONNECTIONS, METRIC_QUIC_WSS_FALLBACK_TOTAL};

use super::sfu_wiring::SfuWiringBundle;
use super::wiring::{CoreInfra, SyncServices, VsaModules};
use super::{AppState, GatewayConfig};

/// `OpenMetrics` histogram for `ClusterBroker` cross-node fanout latency (`api-design.md` §4.2).
pub(super) const METRIC_CLUSTER_BROKER_FANOUT_LATENCY_MS: &str = "cluster_broker_fanout_latency_ms";

/// Assembled Phase 4 runtime subsystems attached to [`super::AppState`].
pub(super) struct Phase4Bundle {
    pub(super) shard_router: Arc<ShardRouter>,
    pub(super) replica_selector: Arc<ReadReplicaSelector>,
    pub(super) region_directory: Arc<RegionMediaDirectory>,
    pub(super) detail_coalescer:
        Arc<SingleflightCoalescer<RoomReadKey, Option<ConversationDetailDto>>>,
    pub(super) e2ee: E2eeState,
    pub(super) telemetry: TelemetryState,
    pub(super) telemetry_rx: Arc<Mutex<Option<mpsc::Receiver<Vec<NormalizedTelemetryRow>>>>>,
    pub(super) quic_active_connections: Arc<AtomicUsize>,
    pub(super) admin_cluster: Arc<AdminClusterRuntime>,
}

/// Binds [`ClusterBroker`] when `CLUSTER_ENABLED=true`, else falls back to [`InProcessBroker`].
pub(super) async fn build_message_broker(
    cfg: &GatewayConfig,
    clock: &Arc<dyn Clock>,
) -> Result<(Arc<dyn MessageBroker>, Option<Arc<ClusterBroker>>), AppError> {
    if !cfg.cluster.enabled {
        return Ok((Arc::new(InProcessBroker::new(DEFAULT_TOPIC_CAPACITY)), None));
    }
    let listen_raw =
        cfg.cluster
            .broker_listen_addr
            .as_deref()
            .ok_or_else(|| AppError::InvalidInput {
                message: "CLUSTER_BROKER_LISTEN_ADDR is required when CLUSTER_ENABLED=true"
                    .to_owned(),
            })?;
    let listen_addr: SocketAddr = listen_raw.parse().map_err(|_| AppError::InvalidInput {
        message: format!("invalid CLUSTER_BROKER_LISTEN_ADDR '{listen_raw}'"),
    })?;
    let mut peers = Vec::with_capacity(cfg.cluster.broker_peers.len());
    for raw_peer in &cfg.cluster.broker_peers {
        let addr: SocketAddr = raw_peer.parse().map_err(|_| AppError::InvalidInput {
            message: format!("invalid CLUSTER_BROKER_PEERS entry '{raw_peer}'"),
        })?;
        peers.push(addr);
    }

    let mut broker_cfg = ClusterBrokerConfig::new(&cfg.cluster.node_id, listen_addr, peers);
    broker_cfg.shared_secret = cfg.cluster.shared_secret.clone();
    let cluster = Arc::new(ClusterBroker::bind_with_clock(broker_cfg, Arc::clone(clock)).await?);
    Ok((
        Arc::clone(&cluster) as Arc<dyn MessageBroker>,
        Some(cluster),
    ))
}

/// Hydrates Phase 4 sharding, Geo-Region directory, singleflight coalescer, E2EE & telemetry state.
pub(super) async fn build_phase4_bundle(
    pool: &PgPool,
    cfg: &GatewayConfig,
    core: &CoreInfra,
    clock: &Arc<dyn Clock>,
) -> Result<Phase4Bundle, AppError> {
    register_phase4_metrics();

    let shard_router = hydrate_shard_router(pool).await;
    let replica_selector = build_replica_selector(&cfg.shard, clock);
    let region_directory = hydrate_region_directory(pool, &cfg.region_media).await?;
    let detail_coalescer = build_detail_coalescer(&cfg.cluster);

    let e2ee = E2eeState {
        repo: Arc::new(PgE2eeRepository::new(pool.clone())),
        broker: Arc::clone(&core.broker),
        rate_limiter: Arc::clone(&core.rate_limiter),
        audit: Arc::clone(&core.audit),
        clock: Arc::clone(clock),
    };
    let (telemetry, telemetry_rx) = TelemetryState::new(
        cfg.telemetry.clone(),
        Arc::clone(&core.rate_limiter),
        Arc::clone(clock),
    );
    let quic_active_connections = Arc::new(AtomicUsize::new(0));
    let admin_cluster = Arc::new(AdminClusterRuntime {
        cluster_enabled: cfg.cluster.enabled,
        node_id: cfg.cluster.node_id.clone(),
        cluster_broker: core.cluster_broker.clone(),
        shard_router: Arc::clone(&shard_router),
        replica_selector: Arc::clone(&replica_selector),
        detail_coalescer: Arc::clone(&detail_coalescer),
        quic_enabled: cfg.quic.enabled,
        quic_active_connections: Arc::clone(&quic_active_connections),
    });

    Ok(Phase4Bundle {
        shard_router,
        replica_selector,
        region_directory,
        detail_coalescer,
        e2ee,
        telemetry,
        telemetry_rx: Arc::new(Mutex::new(Some(telemetry_rx))),
        quic_active_connections,
        admin_cluster,
    })
}

/// Wraps an active [`ClusterBroker`] for `/readyz` health verification.
#[must_use]
pub(super) fn build_cluster_probe(
    cluster_broker: Option<&Arc<ClusterBroker>>,
) -> Option<Arc<dyn crate::modules::probes::ClusterBrokerProbe>> {
    cluster_broker.map(|cb| Arc::new(LiveClusterBrokerProbe::new(Arc::clone(cb))) as Arc<_>)
}

async fn hydrate_shard_router(pool: &PgPool) -> Arc<ShardRouter> {
    let router = load_cluster_shard_ranges(pool)
        .await
        .and_then(|ranges| {
            if ranges.is_empty() {
                Ok(ShardRouter::single_node_default())
            } else {
                ShardRouter::from_ranges(ranges)
            }
        })
        .unwrap_or_else(|err| {
            log_phase4_fallback("cluster_shard_map", &err);
            ShardRouter::single_node_default()
        });
    Arc::new(router)
}

fn build_replica_selector(cfg: &ShardConfig, clock: &Arc<dyn Clock>) -> Arc<ReadReplicaSelector> {
    let keys: Vec<String> = (0..cfg.read_replica_urls.len())
        .map(|idx| format!("replica_{idx}"))
        .collect();
    Arc::new(ReadReplicaSelector::new(
        "primary",
        keys,
        cfg.max_replica_lag_ms,
        clock.now_unix_millis(),
    ))
}

async fn hydrate_region_directory(
    pool: &PgPool,
    cfg: &RegionMediaConfig,
) -> Result<Arc<RegionMediaDirectory>, AppError> {
    let dir = Arc::new(
        RegionMediaDirectory::new(RegionRoutingPolicy::from(cfg)).map_err(AppError::from)?,
    );
    let endpoints = load_media_region_endpoints(pool)
        .await
        .unwrap_or_else(|err| {
            log_phase4_fallback("media_region_endpoints", &err);
            Vec::new()
        });
    for ep in endpoints {
        let _ = dir.upsert_region(ep);
    }
    Ok(dir)
}

fn log_phase4_fallback(table: &'static str, err: &AppError) {
    warn!(
        service = "gateway",
        table,
        error_code = err.error_code().as_str(),
        "Phase 4 table hydration fell back to single-node defaults"
    );
}

fn build_detail_coalescer(
    cfg: &ClusterConfig,
) -> Arc<SingleflightCoalescer<RoomReadKey, Option<ConversationDetailDto>>> {
    Arc::new(SingleflightCoalescer::new(SingleflightConfig {
        max_waiters_per_key: cfg.singleflight_max_waiters,
        max_in_flight_keys: DEFAULT_SINGLEFLIGHT_MAX_KEYS,
        timeout: Duration::from_millis(cfg.singleflight_timeout_ms),
    }))
}

fn register_phase4_metrics() {
    describe_counter!(
        METRIC_SINGLEFLIGHT_COALESCED_TOTAL,
        "Total concurrent room snapshot requests coalesced by SingleflightCoalescer"
    );
    describe_histogram!(
        METRIC_CLUSTER_BROKER_FANOUT_LATENCY_MS,
        "Inter-node ClusterBroker fanout latency in milliseconds"
    );
    describe_gauge!(
        METRIC_QUIC_ACTIVE_CONNECTIONS,
        "Current number of active QUIC bidirectional client sessions"
    );
    describe_counter!(
        METRIC_QUIC_WSS_FALLBACK_TOTAL,
        "Total client transport fallbacks from QUIC to WSS"
    );
    describe_counter!(
        METRIC_REGION_FAILOVER_TOTAL,
        "Total Geo-SFU/TURN regional failovers triggered by health or CPU thresholds"
    );
    counter!(METRIC_SINGLEFLIGHT_COALESCED_TOTAL).increment(0);
    counter!(METRIC_QUIC_WSS_FALLBACK_TOTAL).increment(0);
    counter!(METRIC_REGION_FAILOVER_TOTAL).increment(0);
    gauge!(METRIC_QUIC_ACTIVE_CONNECTIONS).set(0.0);
}

pub(super) type StoragePair = (Arc<dyn ObjectStorage>, Option<Arc<LocalFsStorage>>);

pub(super) fn build_object_storage(cfg: &GatewayConfig) -> Result<StoragePair, AppError> {
    if let Some(s3_cfg) = cfg.s3.as_ref() {
        let s3 = Arc::new(S3PresignedStorage::new(s3_cfg)?);
        return Ok((s3, None));
    }
    let local = Arc::new(LocalFsStorage::new(
        cfg.local_media_dir.clone(),
        cfg.public_base_url.clone(),
    ));
    Ok((Arc::clone(&local) as Arc<dyn ObjectStorage>, Some(local)))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compose_app_state(
    pool: PgPool,
    cfg: &GatewayConfig,
    clock: Arc<dyn Clock>,
    core: CoreInfra,
    sfu: SfuWiringBundle,
    phase4: Phase4Bundle,
    sync: SyncServices,
    modules: VsaModules,
    push: Arc<crate::push::PushDispatcher>,
    call_signaling: Arc<crate::signaling::CallSignalingManager>,
    ws_deps: Arc<crate::ws::WsSessionDeps>,
    admin_socket: Arc<crate::admin_socket::AdminSocketState>,
) -> AppState {
    AppState {
        pool,
        config_store: core.config_store,
        clock,
        jwt: core.jwt,
        trusted_proxies: cfg.trusted_proxies.clone(),
        rate_limiter: core.rate_limiter,
        broker: core.broker,
        cluster_broker: core.cluster_broker,
        shard_router: phase4.shard_router,
        replica_selector: phase4.replica_selector,
        region_directory: phase4.region_directory,
        detail_coalescer: phase4.detail_coalescer,
        quic_active_connections: phase4.quic_active_connections,
        audit: core.audit,
        breakers: core.breakers,
        storage: core.storage,
        push,
        call_signaling,
        sfu_config: sfu.config,
        sfu_backend: sfu.router_backend,
        sfu_tracked_backend: sfu.tracked_backend,
        sfu_token_signer: sfu.join_token_signer,
        ws_hub: core.ws_hub,
        ws_deps,
        admin_socket,
        ttl_gc: sync.ttl_gc,
        seq_allocator: sync.seq_allocator,
        watermark: sync.watermark,
        tombstone: sync.tombstone,
        group_fanout: sync.group_fanout,
        auth: modules.auth,
        blocks: modules.blocks,
        calls: modules.calls,
        conversations: modules.conversations,
        devices: modules.devices,
        e2ee: phase4.e2ee,
        invites: modules.invites,
        media: modules.media,
        probes: modules.probes,
        reports: modules.reports,
        telemetry: phase4.telemetry,
        users: modules.users,
        telemetry_rx: phase4.telemetry_rx,
    }
}
