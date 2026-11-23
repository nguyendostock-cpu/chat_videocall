//! Phase 3 SFU router initialization, conversation eviction bridge, and `/sfu-token` tracking (`WP-28a`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use sqlx::PgPool;
use uuid::Uuid;

use chat_common::clock::Clock;
use chat_common::config::SfuConfig;
use chat_common::error::AppError;
use chat_sfu_node::{
    SfuControlEnvelope, SfuControlOutcome, SfuEmittedEvent, SfuError, SfuHealthStatus,
    SfuMediaBackend, SfuRoomSpec, SfuRoomSummary, SfuRouterBackend, SfuTokenVerifier,
};

use crate::admin_socket::AdminSocketState;
use crate::modules::calls::CallJoinTokenSigner;
use crate::modules::conversations::{ConversationSfuKickHook, ConversationsState};
use crate::modules::probes::{ProbesState, RouterSfuProbe};
use crate::signaling::CallSignalingManager;

use super::GatewayConfig;
use super::wiring::CoreInfra;

#[derive(Debug, Clone)]
struct TrackedSfuRoom {
    conversation_id: Uuid,
    kicked_users: HashSet<Uuid>,
}

/// [`SfuMediaBackend`] decorator tracking `room_id -> conversation_id` even for
/// rooms created directly via `POST /api/v1/calls/{call_id}/sfu-token`.
///
/// Ensures `DELETE /api/v1/conversations/{id}/members/{user_id}` (`US-025` AC#3)
/// evicts participants across both P2P-upgraded rooms and direct SFU rooms.
#[derive(Debug)]
pub struct TrackedSfuBackend {
    inner: Arc<SfuRouterBackend>,
    rooms: Mutex<HashMap<String, TrackedSfuRoom>>,
}

impl TrackedSfuBackend {
    /// Wraps an initialized [`SfuRouterBackend`].
    #[must_use]
    pub fn new(inner: Arc<SfuRouterBackend>) -> Self {
        Self {
            inner,
            rooms: Mutex::new(HashMap::new()),
        }
    }

    /// Returns room IDs associated with `conversation_id` where `user_id` has not yet been kicked.
    #[must_use]
    pub fn unkicked_rooms_for_conversation(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Vec<String> {
        let guard = self.lock_rooms();
        guard
            .iter()
            .filter_map(|(room_id, meta)| {
                if meta.conversation_id == conversation_id && !meta.kicked_users.contains(&user_id)
                {
                    Some(room_id.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    fn lock_rooms(&self) -> std::sync::MutexGuard<'_, HashMap<String, TrackedSfuRoom>> {
        self.rooms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[async_trait]
impl SfuMediaBackend for TrackedSfuBackend {
    async fn health_check(&self) -> Result<SfuHealthStatus, SfuError> {
        self.inner.health_check().await
    }

    async fn allocate_room(&self, spec: SfuRoomSpec) -> Result<SfuRoomSummary, SfuError> {
        let room_id = spec.room_id.clone();
        let conversation_id = spec.conversation_id;
        let summary = self.inner.allocate_room(spec).await?;
        let mut guard = self.lock_rooms();
        guard.entry(room_id).or_insert_with(|| TrackedSfuRoom {
            conversation_id,
            kicked_users: HashSet::new(),
        });
        Ok(summary)
    }

    async fn handle_control(&self, cmd: SfuControlEnvelope) -> Result<SfuControlOutcome, SfuError> {
        self.inner.handle_control(cmd).await
    }

    async fn kick_participant(
        &self,
        room_id: &str,
        user_id: Uuid,
    ) -> Result<Vec<SfuEmittedEvent>, SfuError> {
        let events = self.inner.kick_participant(room_id, user_id).await?;
        let mut guard = self.lock_rooms();
        if let Some(meta) = guard.get_mut(room_id) {
            meta.kicked_users.insert(user_id);
        }
        Ok(events)
    }

    async fn close_room(&self, room_id: &str) -> Result<(), SfuError> {
        self.inner.close_room(room_id).await?;
        self.lock_rooms().remove(room_id);
        Ok(())
    }

    async fn reap_empty_rooms(
        &self,
        now_unix_secs: i64,
        empty_timeout_secs: u64,
    ) -> Result<Vec<String>, SfuError> {
        let reaped = self
            .inner
            .reap_empty_rooms(now_unix_secs, empty_timeout_secs)
            .await?;
        if !reaped.is_empty() {
            let mut guard = self.lock_rooms();
            for room_id in &reaped {
                guard.remove(room_id);
            }
        }
        Ok(reaped)
    }

    async fn list_rooms(&self) -> Result<Vec<SfuRoomSummary>, SfuError> {
        self.inner.list_rooms().await
    }
}

/// Bridge connecting `conversations::remove_member` post-commit eviction to `CallSignalingManager`
/// and any `/sfu-token`-created rooms tracked in [`TrackedSfuBackend`].
#[derive(Debug)]
pub(super) struct CallSignalingKickHook {
    sfu_enabled: bool,
    call_signaling: Arc<CallSignalingManager>,
    tracked_sfu: Arc<TrackedSfuBackend>,
}

impl CallSignalingKickHook {
    /// Creates a conversation eviction hook targeting active SFU rooms.
    #[must_use]
    pub(super) const fn new(
        sfu_enabled: bool,
        call_signaling: Arc<CallSignalingManager>,
        tracked_sfu: Arc<TrackedSfuBackend>,
    ) -> Self {
        Self {
            sfu_enabled,
            call_signaling,
            tracked_sfu,
        }
    }
}

#[async_trait]
impl ConversationSfuKickHook for CallSignalingKickHook {
    async fn kick_participant_from_conversation(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<usize, AppError> {
        if !self.sfu_enabled {
            return Ok(0);
        }
        let mut total = self
            .call_signaling
            .kick_participant_from_conversation(conversation_id, user_id)
            .await?;
        let remaining = self
            .tracked_sfu
            .unkicked_rooms_for_conversation(conversation_id, user_id);
        for room_id in remaining {
            match self
                .call_signaling
                .kick_participant(&room_id, user_id)
                .await
            {
                Ok(n) => total += n,
                Err(AppError::NotFound) => {}
                Err(err) => return Err(err),
            }
        }
        Ok(total)
    }
}

/// Constructed SFU dependencies shared by [`AppState`](super::AppState), HTTP calls routes,
/// WebSocket signaling, readiness probes, and admin stats.
pub(super) struct SfuWiringBundle {
    pub(super) config: Arc<SfuConfig>,
    pub(super) router_backend: Arc<SfuRouterBackend>,
    pub(super) tracked_backend: Arc<TrackedSfuBackend>,
    pub(super) join_token_signer: Arc<CallJoinTokenSigner>,
    pub(super) token_verifier: SfuTokenVerifier,
}

pub(super) fn build_sfu_bundle(
    cfg: &GatewayConfig,
    clock: &Arc<dyn Clock>,
) -> Result<SfuWiringBundle, AppError> {
    let config = Arc::new(cfg.sfu.clone());
    let join_token_signer = Arc::new(cfg.build_sfu_token_signer()?);
    let token_verifier = join_token_signer.to_verifier()?;
    let router_backend = Arc::new(
        SfuRouterBackend::from_sfu_config(&config, token_verifier.clone(), Arc::clone(clock))
            .map_err(AppError::from)?,
    );
    let tracked_backend = Arc::new(TrackedSfuBackend::new(Arc::clone(&router_backend)));
    Ok(SfuWiringBundle {
        config,
        router_backend,
        tracked_backend,
        join_token_signer,
        token_verifier,
    })
}

pub(super) fn attach_conversations_kick_hook(
    conversations: ConversationsState,
    sfu_enabled: bool,
    call_signaling: &Arc<CallSignalingManager>,
    tracked_backend: &Arc<TrackedSfuBackend>,
) -> ConversationsState {
    let kick_hook = Arc::new(CallSignalingKickHook::new(
        sfu_enabled,
        Arc::clone(call_signaling),
        Arc::clone(tracked_backend),
    ));
    conversations.with_sfu_kick_hook(kick_hook)
}

pub(super) fn build_probes_state(
    pool: &PgPool,
    core: &CoreInfra,
    sfu_enabled: bool,
    router_backend: &Arc<SfuRouterBackend>,
) -> ProbesState {
    ProbesState::from_pg(
        Arc::clone(&core.config_store),
        pool.clone(),
        core.prometheus.clone(),
    )
    .with_sfu(
        sfu_enabled,
        Some(Arc::new(RouterSfuProbe::new(Arc::clone(router_backend)))),
    )
}

pub(super) fn build_admin_socket_state(
    pool: &PgPool,
    core: &CoreInfra,
    sfu_enabled: bool,
    tracked_backend: &Arc<TrackedSfuBackend>,
    clock: &Arc<dyn Clock>,
) -> Arc<AdminSocketState> {
    Arc::new(
        AdminSocketState::from_pg(
            pool.clone(),
            Arc::clone(&core.ws_hub),
            core.jwt.clone(),
            Arc::clone(&core.config_store),
            Arc::clone(&core.rate_limiter),
            Arc::clone(&core.broker),
            Arc::clone(&core.audit),
            Arc::clone(clock),
        )
        .with_sfu(
            sfu_enabled,
            Some(Arc::clone(tracked_backend) as Arc<dyn SfuMediaBackend>),
        ),
    )
}
