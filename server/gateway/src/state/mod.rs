//! Application state shared across Axum HTTP/2 routes, Binary WebSocket hub, sync-engine,
//! probes, and local admin socket (`WP-09`, `MED-W25-03`).

mod calls_wiring;
mod config;
mod config_env;
mod phase4_wiring;
mod sfu_wiring;
mod wiring;

use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, OnceLock};

use axum::extract::FromRef;
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use sqlx::PgPool;
use tokio::sync::mpsc;
use tracing::info;

use chat_common::clock::{Clock, SystemClock};
use chat_common::config::{RuntimeConfigStore, SfuConfig};
use chat_common::error::AppError;
use chat_common::storage::ObjectStorage;
use chat_sfu_node::SfuRouterBackend;
use chat_sfu_node::region::RegionMediaDirectory;
use chat_sync_engine::broker::{ClusterBroker, MessageBroker};
use chat_sync_engine::coalescer::{RoomReadKey, SingleflightCoalescer};
use chat_sync_engine::group_fanout::{GroupFanoutService, PgGroupFanoutStore};
use chat_sync_engine::seq_allocator::{PgSeqStore, SeqAllocator};
use chat_sync_engine::sharding::{ReadReplicaSelector, ShardRouter};
use chat_sync_engine::tombstone::{PgTombstoneStore, TombstoneService};
use chat_sync_engine::ttl_gc::{PgTtlGcStore, TtlGcRunner};
use chat_sync_engine::watermark::{PgWatermarkStore, WatermarkSyncService};

use crate::admin_socket::AdminSocketState;
use crate::audit::AuditLogger;
use crate::circuit_breaker::ExternalCircuitBreakers;
use crate::middleware::{AuthJwtState, RateLimitState, TrustedProxies};
use crate::modules::auth::AuthState;
use crate::modules::blocks::BlocksState;
use crate::modules::calls::{CallJoinTokenSigner, CallsState};
use crate::modules::conversations::{ConversationDetailDto, ConversationsState};
use crate::modules::devices::DevicesState;
use crate::modules::e2ee::E2eeState;
use crate::modules::invites::InvitesState;
use crate::modules::media::MediaState;
use crate::modules::probes::ProbesState;
use crate::modules::reports::ReportsState;
use crate::modules::telemetry::{NormalizedTelemetryRow, TelemetryState};
use crate::modules::users::UsersState;
use crate::push::PushDispatcher;
use crate::signaling::CallSignalingManager;
use crate::ws::{WsHub, WsSessionDeps};

pub use sfu_wiring::TrackedSfuBackend;
use wiring::{assemble_app_state, build_core_infra};

pub use config::{
    DEFAULT_DB_MAX_CONNECTIONS, DEFAULT_HTTP_BIND_ADDR, DEFAULT_JWT_AUDIENCE, DEFAULT_JWT_ISSUER,
    DEFAULT_METRICS_BIND_ADDR, DEFAULT_TTL_GC_INTERVAL, GatewayConfig,
};

static PROMETHEUS_HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();

/// Root modular-monolith state sharing ONE [`crate::ws::MokaSessionRevocationCache`] across HTTP
/// middleware, `AuthState`, `DevicesState`, `AdminSocketState`, and `WsSessionDeps` (`MED-W25-03`).
#[derive(Debug, Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config_store: Arc<RuntimeConfigStore>,
    pub clock: Arc<dyn Clock>,
    pub jwt: AuthJwtState,
    pub trusted_proxies: TrustedProxies,
    pub rate_limiter: Arc<RateLimitState>,
    pub broker: Arc<dyn MessageBroker>,
    pub cluster_broker: Option<Arc<ClusterBroker>>,
    pub shard_router: Arc<ShardRouter>,
    pub replica_selector: Arc<ReadReplicaSelector>,
    pub region_directory: Arc<RegionMediaDirectory>,
    pub detail_coalescer: Arc<SingleflightCoalescer<RoomReadKey, Option<ConversationDetailDto>>>,
    pub quic_active_connections: Arc<AtomicUsize>,
    pub audit: Arc<AuditLogger>,
    pub breakers: ExternalCircuitBreakers,
    pub storage: Arc<dyn ObjectStorage>,
    pub push: Arc<PushDispatcher>,
    pub call_signaling: Arc<CallSignalingManager>,
    pub sfu_config: Arc<SfuConfig>,
    pub sfu_backend: Arc<SfuRouterBackend>,
    pub sfu_tracked_backend: Arc<TrackedSfuBackend>,
    pub sfu_token_signer: Arc<CallJoinTokenSigner>,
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
    pub calls: CallsState,
    pub conversations: ConversationsState,
    pub devices: DevicesState,
    pub e2ee: E2eeState,
    pub invites: InvitesState,
    pub media: MediaState,
    pub probes: ProbesState,
    pub reports: ReportsState,
    pub telemetry: TelemetryState,
    pub users: UsersState,
    telemetry_rx: Arc<Mutex<Option<mpsc::Receiver<Vec<NormalizedTelemetryRow>>>>>,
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
        let core = build_core_infra(&pool, cfg, &clock).await?;
        if hydrate_revocations {
            let hydrated = core.jwt.hydrate_from_db(&pool).await?;
            info!(
                service = "gateway",
                hydrated_revocations = hydrated,
                "shared revocation cache initialized across HTTP, WS and AdminSocket"
            );
        }
        assemble_app_state(pool, cfg, clock, core).await
    }

    /// Takes the bounded telemetry ingest receiver once so [`crate::app::RunningGateway`] spawns
    /// the background Zero-PII DB writer task.
    #[must_use]
    pub fn take_telemetry_rx(&self) -> Option<mpsc::Receiver<Vec<NormalizedTelemetryRow>>> {
        self.telemetry_rx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    /// Restarts an SFU media worker shard and pushes `ReconnectMedia` (67) notices
    /// to every connected peer in impacted rooms (`US-025`, `WP-28a`).
    pub async fn restart_sfu_worker(&self, worker_id: usize) -> Result<usize, AppError> {
        let notices = self
            .sfu_backend
            .restart_worker(worker_id)
            .await
            .map_err(AppError::from)?;
        let delivered = notices
            .into_iter()
            .map(|notice| {
                self.call_signaling.broadcast_reconnect_media(
                    &notice.room_id,
                    &notice.reason,
                    crate::signaling::DEFAULT_RECONNECT_MAX_JITTER_MS,
                )
            })
            .sum();
        Ok(delivered)
    }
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
    CallsState => calls,
    ConversationsState => conversations,
    DevicesState => devices,
    E2eeState => e2ee,
    InvitesState => invites,
    MediaState => media,
    ProbesState => probes,
    ReportsState => reports,
    TelemetryState => telemetry,
    UsersState => users,
    Arc<WsSessionDeps> => ws_deps,
);

#[cfg(test)]
mod tests;
