//! Application state shared across Axum HTTP/2 routes, Binary WebSocket hub, sync-engine,
//! probes, and local admin socket (`WP-09`, `MED-W25-03`).

mod config;

use std::sync::{Arc, OnceLock};

use axum::extract::FromRef;
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use sqlx::PgPool;
use tracing::info;

use chat_common::clock::{Clock, SystemClock};
use chat_common::config::RuntimeConfigStore;
use chat_common::error::AppError;
use chat_common::storage::{LocalFsStorage, ObjectStorage, S3PresignedStorage};
use chat_sync_engine::broker::{DEFAULT_TOPIC_CAPACITY, InProcessBroker, MessageBroker};
use chat_sync_engine::group_fanout::{GroupFanoutService, PgGroupFanoutStore};
use chat_sync_engine::seq_allocator::{PgSeqStore, SeqAllocator};
use chat_sync_engine::tombstone::{
    DEFAULT_TOMBSTONE_RETENTION_DAYS, PgTombstoneStore, TombstoneService,
};
use chat_sync_engine::ttl_gc::{NoopDiskUsageProbe, PgTtlGcStore, TtlGcRunner};
use chat_sync_engine::watermark::{PgWatermarkStore, WatermarkSyncService};

use crate::admin_socket::AdminSocketState;
use crate::audit::AuditLogger;
use crate::circuit_breaker::ExternalCircuitBreakers;
use crate::middleware::{AuthJwtState, RateLimitState, TrustedProxies};
use crate::modules::auth::AuthState;
use crate::modules::blocks::BlocksState;
use crate::modules::conversations::ConversationsState;
use crate::modules::devices::DevicesState;
use crate::modules::invites::InvitesState;
use crate::modules::media::MediaState;
use crate::modules::probes::ProbesState;
use crate::modules::users::UsersState;
use crate::ws::{MokaSessionRevocationCache, WsHub, WsSessionDeps};
use crate::ws_dispatch::{GatewayWsDeps, GatewayWsDispatcher};

pub use config::{
    DEFAULT_DB_MAX_CONNECTIONS, DEFAULT_HTTP_BIND_ADDR, DEFAULT_JWT_AUDIENCE, DEFAULT_JWT_ISSUER,
    DEFAULT_METRICS_BIND_ADDR, DEFAULT_TTL_GC_INTERVAL, GatewayConfig,
};

static PROMETHEUS_HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();

/// Root modular-monolith state sharing ONE [`MokaSessionRevocationCache`] across HTTP middleware,
/// `AuthState`, `DevicesState`, `AdminSocketState`, and `WsSessionDeps` (`MED-W25-03`).
#[derive(Debug, Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config_store: Arc<RuntimeConfigStore>,
    pub clock: Arc<dyn Clock>,
    pub jwt: AuthJwtState,
    pub trusted_proxies: TrustedProxies,
    pub rate_limiter: Arc<RateLimitState>,
    pub broker: Arc<dyn MessageBroker>,
    pub audit: Arc<AuditLogger>,
    pub breakers: ExternalCircuitBreakers,
    pub storage: Arc<dyn ObjectStorage>,
    pub ws_hub: Arc<WsHub>,
    pub ws_deps: Arc<WsSessionDeps>,
    pub admin_socket: Arc<AdminSocketState>,
    pub ttl_gc: Arc<TtlGcRunner<PgTtlGcStore>>,
    pub seq_allocator: Arc<SeqAllocator<PgSeqStore>>,
    pub watermark: Arc<WatermarkSyncService<PgWatermarkStore>>,
    pub tombstone: Arc<TombstoneService<PgTombstoneStore>>,
    pub group_fanout: Arc<GroupFanoutService<PgGroupFanoutStore>>,
    pub auth: AuthState,
    pub blocks: BlocksState,
    pub conversations: ConversationsState,
    pub devices: DevicesState,
    pub invites: InvitesState,
    pub media: MediaState,
    pub probes: ProbesState,
    pub users: UsersState,
}

impl AppState {
    /// Builds production [`AppState`], wires every VSA module + sync-engine service, and hydrates
    /// the single shared `MokaSessionRevocationCache` from `PostgreSQL` (`MED-W25-03`).
    pub async fn build(pool: PgPool, cfg: &GatewayConfig) -> Result<Self, AppError> {
        Self::build_with_clock(pool, cfg, Arc::new(SystemClock), true).await
    }

    /// Builds [`AppState`] with an injectable [`Clock`] and optional startup revocation hydration.
    pub async fn build_with_clock(
        pool: PgPool,
        cfg: &GatewayConfig,
        clock: Arc<dyn Clock>,
        hydrate_revocations: bool,
    ) -> Result<Self, AppError> {
        let core = build_core_infra(&pool, cfg, &clock)?;
        if hydrate_revocations {
            let hydrated = core.jwt.hydrate_from_db(&pool).await?;
            info!(
                service = "gateway",
                hydrated_revocations = hydrated,
                "shared revocation cache initialized across HTTP, WS and AdminSocket"
            );
        }
        Ok(assemble_app_state(pool, cfg, clock, core))
    }
}

struct CoreInfra {
    config_store: Arc<RuntimeConfigStore>,
    jwt: AuthJwtState,
    rate_limiter: Arc<RateLimitState>,
    broker: Arc<dyn MessageBroker>,
    audit: Arc<AuditLogger>,
    breakers: ExternalCircuitBreakers,
    storage: Arc<dyn ObjectStorage>,
    local_fs: Option<Arc<LocalFsStorage>>,
    ws_hub: Arc<WsHub>,
    prometheus: PrometheusHandle,
}

fn build_core_infra(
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
    let broker: Arc<dyn MessageBroker> = Arc::new(InProcessBroker::new(DEFAULT_TOPIC_CAPACITY));
    let audit = Arc::new(AuditLogger::from_pg(
        pool.clone(),
        *cfg.audit_log_salt.expose(),
    ));
    let breakers = ExternalCircuitBreakers::with_defaults(Arc::clone(clock))?;
    let (storage, local_fs) = build_object_storage(cfg)?;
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
        audit,
        breakers,
        storage,
        local_fs,
        ws_hub,
        prometheus,
    })
}

fn assemble_app_state(
    pool: PgPool,
    cfg: &GatewayConfig,
    clock: Arc<dyn Clock>,
    core: CoreInfra,
) -> AppState {
    let sync = build_sync_services(&pool, &core, &clock);
    let modules = build_vsa_modules(&pool, cfg, &core, &clock);
    let ws_deps = build_ws_session_deps(&core, &sync, &modules, &clock);
    let admin_socket = Arc::new(AdminSocketState::from_pg(
        pool.clone(),
        Arc::clone(&core.ws_hub),
        core.jwt.clone(),
        Arc::clone(&core.config_store),
        Arc::clone(&core.rate_limiter),
        Arc::clone(&core.broker),
        Arc::clone(&core.audit),
        Arc::clone(&clock),
    ));

    AppState {
        pool,
        config_store: core.config_store,
        clock,
        jwt: core.jwt,
        trusted_proxies: cfg.trusted_proxies.clone(),
        rate_limiter: core.rate_limiter,
        broker: core.broker,
        audit: core.audit,
        breakers: core.breakers,
        storage: core.storage,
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
        conversations: modules.conversations,
        devices: modules.devices,
        invites: modules.invites,
        media: modules.media,
        probes: modules.probes,
        users: modules.users,
    }
}

struct SyncServices {
    ttl_gc: Arc<TtlGcRunner<PgTtlGcStore>>,
    seq_allocator: Arc<SeqAllocator<PgSeqStore>>,
    watermark: Arc<WatermarkSyncService<PgWatermarkStore>>,
    tombstone: Arc<TombstoneService<PgTombstoneStore>>,
    group_fanout: Arc<GroupFanoutService<PgGroupFanoutStore>>,
}

fn build_sync_services(pool: &PgPool, core: &CoreInfra, clock: &Arc<dyn Clock>) -> SyncServices {
    SyncServices {
        ttl_gc: Arc::new(TtlGcRunner::from_pool(
            pool.clone(),
            Arc::clone(&core.storage),
            Arc::clone(&core.config_store),
            Arc::new(NoopDiskUsageProbe),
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

struct VsaModules {
    auth: AuthState,
    blocks: BlocksState,
    conversations: ConversationsState,
    devices: DevicesState,
    invites: InvitesState,
    media: MediaState,
    probes: ProbesState,
    users: UsersState,
}

fn build_vsa_modules(
    pool: &PgPool,
    cfg: &GatewayConfig,
    core: &CoreInfra,
    clock: &Arc<dyn Clock>,
) -> VsaModules {
    VsaModules {
        auth: AuthState::from_pg(
            pool.clone(),
            core.jwt.clone(),
            Arc::clone(&core.config_store),
            Arc::clone(&core.rate_limiter),
            Arc::clone(&core.broker),
            Arc::clone(&core.audit),
            Arc::clone(clock),
        ),
        blocks: BlocksState::from_pg(
            pool.clone(),
            Arc::clone(&core.rate_limiter),
            Arc::clone(&core.broker),
            Arc::clone(&core.audit),
            Arc::clone(clock),
        ),
        conversations: ConversationsState::from_pg(
            pool.clone(),
            Arc::clone(&core.rate_limiter),
            Arc::clone(&core.broker),
            Arc::clone(clock),
        ),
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
        media: MediaState::from_pg(
            pool.clone(),
            Arc::clone(&core.storage),
            core.local_fs.clone(),
            Arc::clone(&core.breakers.object_storage),
            Arc::clone(&core.config_store),
            Arc::clone(&core.rate_limiter),
            Arc::clone(clock),
            cfg.public_base_url.clone(),
        ),
        probes: ProbesState::from_pg(
            Arc::clone(&core.config_store),
            pool.clone(),
            core.prometheus.clone(),
        ),
        users: UsersState::from_pg(pool.clone(), Arc::clone(&core.rate_limiter)),
    }
}

fn build_ws_session_deps(
    core: &CoreInfra,
    sync: &SyncServices,
    modules: &VsaModules,
    clock: &Arc<dyn Clock>,
) -> Arc<WsSessionDeps> {
    let dispatcher = Arc::new(GatewayWsDispatcher::new(GatewayWsDeps {
        hub: Arc::clone(&core.ws_hub),
        broker: Arc::clone(&core.broker),
        conversations: Arc::clone(&modules.conversations.repo),
        block_checker: modules.blocks.block_checker(),
        rate_limiter: Arc::clone(&core.rate_limiter),
        seq_allocator: Arc::clone(&sync.seq_allocator),
        watermark: Arc::clone(&sync.watermark),
        tombstone: Arc::clone(&sync.tombstone),
        group_fanout: Arc::clone(&sync.group_fanout),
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

type StoragePair = (Arc<dyn ObjectStorage>, Option<Arc<LocalFsStorage>>);

fn build_object_storage(cfg: &GatewayConfig) -> Result<StoragePair, AppError> {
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

/// Installs the global Prometheus recorder once per process and returns a cloneable handle.
#[must_use]
pub fn install_or_get_prometheus_handle() -> PrometheusHandle {
    PROMETHEUS_HANDLE
        .get_or_init(|| {
            PrometheusBuilder::new()
                .install_recorder()
                .unwrap_or_else(|_| PrometheusBuilder::new().build_recorder().handle())
        })
        .clone()
}

macro_rules! impl_from_app_state {
    ($($ty:ty => $field:ident),+ $(,)?) => {
        $(
            impl FromRef<AppState> for $ty {
                fn from_ref(state: &AppState) -> Self {
                    state.$field.clone()
                }
            }
        )+
    };
}

impl_from_app_state!(
    AuthJwtState => jwt,
    TrustedProxies => trusted_proxies,
    AuthState => auth,
    BlocksState => blocks,
    ConversationsState => conversations,
    DevicesState => devices,
    InvitesState => invites,
    MediaState => media,
    ProbesState => probes,
    UsersState => users,
    Arc<WsSessionDeps> => ws_deps,
);

#[cfg(test)]
mod tests;
