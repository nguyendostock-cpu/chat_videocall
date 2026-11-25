//! Internal dependency wiring for [`super::AppState`] (`WP-09`, `HRK-G3-01`, `HRK-G3-03`).

use std::sync::Arc;

use metrics_exporter_prometheus::PrometheusHandle;
use sqlx::PgPool;

use chat_common::clock::Clock;
use chat_common::config::RuntimeConfigStore;
use chat_common::error::AppError;
use chat_common::storage::{LocalFsStorage, ObjectStorage};
use chat_sfu_node::SfuMediaBackend;
use chat_sync_engine::broker::{ClusterBroker, MessageBroker};
use chat_sync_engine::group_fanout::{GroupFanoutService, PgGroupFanoutStore};
use chat_sync_engine::seq_allocator::{PgSeqStore, SeqAllocator};
use chat_sync_engine::tombstone::{
    DEFAULT_TOMBSTONE_RETENTION_DAYS, PgTombstoneStore, TombstoneService,
};
use chat_sync_engine::ttl_gc::{
    DiskUsageProbe, LocalPathDiskUsageProbe, PgTtlGcStore, TtlGcRunner,
};
use chat_sync_engine::watermark::{PgWatermarkStore, WatermarkSyncService};

use crate::audit::AuditLogger;
use crate::circuit_breaker::ExternalCircuitBreakers;
use crate::middleware::{AuthJwtState, RateLimitState};
use crate::modules::auth::AuthState;
use crate::modules::blocks::BlocksState;
use crate::modules::calls::{CallsState, PgCallMembershipChecker};
use crate::modules::conversations::ConversationsState;
use crate::modules::devices::DevicesState;
use crate::modules::invites::InvitesState;
use crate::modules::media::MediaState;
use crate::modules::probes::ProbesState;
use crate::modules::reports::ReportsState;
use crate::modules::users::{AccountDeletionDeps, UsersState};
use crate::signaling::CallSignalingManager;
use crate::ws::{MokaSessionRevocationCache, WsHub, WsSessionDeps};
use crate::ws_dispatch::{GatewayWsDeps, GatewayWsDispatcher};

use super::calls_wiring::{
    SignalingWiringInputs, attach_calls_active_query, build_push_and_signaling,
};
use super::phase4_wiring::{
    Phase4Bundle, build_cluster_probe, build_message_broker, build_object_storage,
    build_phase4_bundle, compose_app_state,
};
use super::sfu_wiring::{
    SfuWiringBundle, attach_conversations_kick_hook, build_admin_socket_state, build_probes_state,
    build_sfu_bundle,
};
use super::{AppState, GatewayConfig, install_or_get_prometheus_handle};

pub(super) struct CoreInfra {
    pub(super) config_store: Arc<RuntimeConfigStore>,
    pub(super) jwt: AuthJwtState,
    pub(super) rate_limiter: Arc<RateLimitState>,
    pub(super) broker: Arc<dyn MessageBroker>,
    pub(super) cluster_broker: Option<Arc<ClusterBroker>>,
    pub(super) audit: Arc<AuditLogger>,
    pub(super) breakers: ExternalCircuitBreakers,
    pub(super) storage: Arc<dyn ObjectStorage>,
    pub(super) local_fs: Option<Arc<LocalFsStorage>>,
    pub(super) disk_probe: Arc<dyn DiskUsageProbe>,
    pub(super) ws_hub: Arc<WsHub>,
    pub(super) prometheus: PrometheusHandle,
}

pub(super) struct SyncServices {
    pub(super) ttl_gc: Arc<TtlGcRunner<PgTtlGcStore>>,
    pub(super) seq_allocator: Arc<SeqAllocator<PgSeqStore>>,
    pub(super) watermark: Arc<WatermarkSyncService<PgWatermarkStore>>,
    pub(super) tombstone: Arc<TombstoneService<PgTombstoneStore>>,
    pub(super) group_fanout: Arc<GroupFanoutService<PgGroupFanoutStore>>,
}

pub(super) struct VsaModules {
    pub(super) auth: AuthState,
    pub(super) blocks: BlocksState,
    pub(super) calls: CallsState,
    pub(super) conversations: ConversationsState,
    pub(super) devices: DevicesState,
    pub(super) invites: InvitesState,
    pub(super) media: MediaState,
    pub(super) probes: ProbesState,
    pub(super) reports: ReportsState,
    pub(super) users: UsersState,
}

pub(super) async fn build_core_infra(
    pool: &PgPool,
    cfg: &GatewayConfig,
    clock: &Arc<dyn Clock>,
) -> Result<CoreInfra, AppError> {
    let config_store = Arc::new(RuntimeConfigStore::new(cfg.runtime.clone())?);
    let jwt_codec = Arc::new(cfg.build_jwt_codec()?);
    // MED-W25-03: Single revocation cache allocation shared across every HTTP/WS/Admin consumer.
    let revoked_sessions = Arc::new(MokaSessionRevocationCache::default());
    let jwt = AuthJwtState::new(jwt_codec, revoked_sessions, Arc::clone(clock));
    let rate_limiter = Arc::new(RateLimitState::new());
    let (broker, cluster_broker) = build_message_broker(cfg, clock).await?;
    let audit = Arc::new(AuditLogger::from_pg(
        pool.clone(),
        *cfg.audit_log_salt.expose(),
    ));
    let breakers = ExternalCircuitBreakers::with_defaults(Arc::clone(clock))?;
    let (storage, local_fs) = build_object_storage(cfg)?;
    let disk_probe: Arc<dyn DiskUsageProbe> =
        Arc::new(LocalPathDiskUsageProbe::new(cfg.local_media_dir.clone()));
    let ws_hub = Arc::new(WsHub::new(
        Some(Arc::clone(&config_store)),
        Arc::clone(clock),
    ));
    let prometheus = install_or_get_prometheus_handle();
    Ok(CoreInfra {
        config_store,
        jwt,
        rate_limiter,
        broker,
        cluster_broker,
        audit,
        breakers,
        storage,
        local_fs,
        disk_probe,
        ws_hub,
        prometheus,
    })
}

pub(super) async fn assemble_app_state(
    pool: PgPool,
    cfg: &GatewayConfig,
    clock: Arc<dyn Clock>,
    core: CoreInfra,
) -> Result<AppState, AppError> {
    let sfu = build_sfu_bundle(cfg, &clock)?;
    let phase4 = build_phase4_bundle(&pool, cfg, &core, &clock).await?;
    let sync = build_sync_services(&pool, &core, &clock);
    let mut modules = build_vsa_modules(&pool, cfg, &core, &clock, &sfu, &phase4);
    let (push, call_signaling) = build_push_and_signaling(SignalingWiringInputs {
        pool: &pool,
        cfg,
        breakers: &core.breakers,
        rate_limiter: &core.rate_limiter,
        ws_hub: &core.ws_hub,
        seq_allocator: &sync.seq_allocator,
        conversations: &modules.conversations.repo,
        block_checker: modules.blocks.block_checker(),
        clock: &clock,
        sfu: &sfu,
    })?;
    modules.calls = attach_calls_active_query(modules.calls, &pool, &call_signaling);
    modules.conversations = attach_conversations_kick_hook(
        modules.conversations,
        cfg.sfu.enabled,
        &call_signaling,
        &sfu.tracked_backend,
    );
    let ws_deps = build_ws_session_deps(&core, &sync, &modules, &phase4, &call_signaling, &clock);
    let admin_socket = Arc::new(
        build_admin_socket_state(&pool, &core, cfg.sfu.enabled, &sfu.tracked_backend, &clock)
            .as_ref()
            .clone()
            .with_cluster_runtime(Arc::clone(&phase4.admin_cluster)),
    );

    Ok(compose_app_state(
        pool,
        cfg,
        clock,
        core,
        sfu,
        phase4,
        sync,
        modules,
        push,
        call_signaling,
        ws_deps,
        admin_socket,
    ))
}

fn build_sync_services(pool: &PgPool, core: &CoreInfra, clock: &Arc<dyn Clock>) -> SyncServices {
    SyncServices {
        ttl_gc: Arc::new(TtlGcRunner::from_pool(
            pool.clone(),
            Arc::clone(&core.storage),
            Arc::clone(&core.config_store),
            Arc::clone(&core.disk_probe),
        )),
        seq_allocator: Arc::new(SeqAllocator::new(
            PgSeqStore::new(pool.clone()),
            Arc::clone(clock),
        )),
        watermark: Arc::new(WatermarkSyncService::new(
            PgWatermarkStore::new(pool.clone()),
            Arc::clone(clock),
        )),
        tombstone: Arc::new(TombstoneService::new(
            PgTombstoneStore::new(pool.clone()),
            Arc::clone(&core.storage),
            Arc::clone(&core.broker),
            Arc::clone(&core.config_store),
            Arc::clone(clock),
            DEFAULT_TOMBSTONE_RETENTION_DAYS,
        )),
        group_fanout: Arc::new(GroupFanoutService::from_pool(
            pool.clone(),
            Arc::clone(&core.broker),
        )),
    }
}

fn build_vsa_modules(
    pool: &PgPool,
    cfg: &GatewayConfig,
    core: &CoreInfra,
    clock: &Arc<dyn Clock>,
    sfu: &SfuWiringBundle,
    phase4: &Phase4Bundle,
) -> VsaModules {
    let auth = AuthState::from_pg(
        pool.clone(),
        core.jwt.clone(),
        Arc::clone(&core.config_store),
        Arc::clone(&core.rate_limiter),
        Arc::clone(&core.broker),
        Arc::clone(&core.audit),
        Arc::clone(clock),
    );
    let users = build_users_state(pool, &auth, core, clock);
    let (calls, reports) = build_phase2_vsa_states(pool, cfg, core, clock, sfu, phase4);
    let probes = build_probes_state(pool, core, cfg.sfu.enabled, &sfu.router_backend).with_cluster(
        cfg.cluster.enabled,
        build_cluster_probe(core.cluster_broker.as_ref()),
    );
    let media = build_media_state(pool, cfg, core, clock);

    VsaModules {
        auth,
        blocks: BlocksState::from_pg(
            pool.clone(),
            Arc::clone(&core.rate_limiter),
            Arc::clone(&core.broker),
            Arc::clone(&core.audit),
            Arc::clone(clock),
        ),
        calls,
        conversations: ConversationsState::from_pg(
            pool.clone(),
            Arc::clone(&core.rate_limiter),
            Arc::clone(&core.broker),
            Arc::clone(clock),
        )
        .with_detail_coalescer(Arc::clone(&phase4.detail_coalescer)),
        devices: DevicesState::from_pg(
            pool.clone(),
            core.jwt.clone(),
            Arc::clone(&core.rate_limiter),
            Arc::clone(&core.broker),
            Arc::clone(&core.audit),
        ),
        invites: InvitesState::from_pg(
            pool.clone(),
            Arc::clone(&core.rate_limiter),
            Arc::clone(&core.broker),
            Arc::clone(&core.audit),
            Arc::clone(clock),
        ),
        media,
        probes,
        reports,
        users,
    }
}

fn build_media_state(
    pool: &PgPool,
    cfg: &GatewayConfig,
    core: &CoreInfra,
    clock: &Arc<dyn Clock>,
) -> MediaState {
    MediaState::from_pg(
        pool.clone(),
        Arc::clone(&core.storage),
        core.local_fs.clone(),
        Arc::clone(&core.breakers.object_storage),
        Arc::clone(&core.config_store),
        Arc::clone(&core.rate_limiter),
        Arc::clone(&core.disk_probe),
        Arc::clone(clock),
        cfg.public_base_url.clone(),
    )
}

fn build_users_state(
    pool: &PgPool,
    auth: &AuthState,
    core: &CoreInfra,
    clock: &Arc<dyn Clock>,
) -> UsersState {
    UsersState::from_pg(pool.clone(), Arc::clone(&core.rate_limiter)).with_account_deletion(
        AccountDeletionDeps::new(
            Arc::clone(&auth.argon2_semaphore),
            auth.argon2_acquire_timeout,
            core.jwt.clone(),
            Arc::clone(&core.broker),
            Arc::clone(&core.audit),
            Arc::clone(clock),
        ),
    )
}

fn build_phase2_vsa_states(
    pool: &PgPool,
    cfg: &GatewayConfig,
    core: &CoreInfra,
    clock: &Arc<dyn Clock>,
    sfu: &SfuWiringBundle,
    phase4: &Phase4Bundle,
) -> (CallsState, ReportsState) {
    let calls = CallsState::new(
        Arc::new(cfg.turn.clone()),
        Arc::clone(&core.rate_limiter),
        Arc::clone(clock),
    )
    .with_sfu(
        Arc::clone(&sfu.config),
        Arc::new(PgCallMembershipChecker::new(pool.clone())),
        Some(Arc::clone(&sfu.tracked_backend) as Arc<dyn SfuMediaBackend>),
        Arc::clone(&sfu.join_token_signer),
    )
    .with_regions(
        Arc::new(cfg.region_media.clone()),
        Some(Arc::clone(&phase4.region_directory)),
    );
    let reports = ReportsState::from_pg(
        pool.clone(),
        Arc::clone(&core.rate_limiter),
        Arc::clone(&core.audit),
        Arc::clone(clock),
    );
    (calls, reports)
}

fn build_ws_session_deps(
    core: &CoreInfra,
    sync: &SyncServices,
    modules: &VsaModules,
    phase4: &Phase4Bundle,
    call_signaling: &Arc<CallSignalingManager>,
    clock: &Arc<dyn Clock>,
) -> Arc<WsSessionDeps> {
    let dispatcher = Arc::new(GatewayWsDispatcher::new(GatewayWsDeps {
        hub: Arc::clone(&core.ws_hub),
        broker: Arc::clone(&core.broker),
        conversations: Arc::clone(&modules.conversations.repo),
        media: Arc::clone(&modules.media.repo),
        block_checker: modules.blocks.block_checker(),
        rate_limiter: Arc::clone(&core.rate_limiter),
        seq_allocator: Arc::clone(&sync.seq_allocator),
        watermark: Arc::clone(&sync.watermark),
        tombstone: Arc::clone(&sync.tombstone),
        group_fanout: Arc::clone(&sync.group_fanout),
        call_signaling: Arc::clone(call_signaling),
        e2ee: Some(Arc::clone(&phase4.e2ee.repo)),
        clock: Arc::clone(clock),
    }));
    Arc::new(WsSessionDeps::new(
        Arc::clone(&core.ws_hub),
        Arc::clone(&core.jwt.jwt_codec),
        core.jwt.revocation_checker(),
        dispatcher,
        Arc::clone(clock),
        Some(Arc::clone(&core.config_store)),
    ))
}
