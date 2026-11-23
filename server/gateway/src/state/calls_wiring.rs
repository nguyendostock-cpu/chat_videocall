//! Phase 2 dependency wiring for [`PushDispatcher`] and [`CallSignalingManager`] (`WP-19a`).

use std::sync::Arc;

use sqlx::PgPool;

use chat_common::clock::Clock;
use chat_common::error::AppError;
use chat_sync_engine::seq_allocator::{PgSeqStore, SeqAllocator};

use chat_sfu_node::SfuMediaBackend;

use crate::circuit_breaker::ExternalCircuitBreakers;
use crate::middleware::RateLimitState;
use crate::modules::blocks::UserBlockChecker;
use crate::modules::conversations::ConversationsRepository;
use crate::push::{BlockCheckPort, PgPushRepository, PushDispatcher, PushTargetLookup};
use crate::signaling::{
    CallEventRecorder, CallRateLimiter, CallSignalingDeps, CallSignalingManager, DirectRoomChecker,
    FacadeDirectRoomChecker, PgSfuInviteChecker, PushPort, SfuInviteChecker, SfuUpgradeDeps,
    SyncEngineCallEventRecorder, WsDeliverer, WsHubDeliverer,
};
use crate::ws::WsHub;

use super::GatewayConfig;
use super::sfu_wiring::SfuWiringBundle;

/// Borrowed infrastructure inputs required to assemble [`PushDispatcher`] and [`CallSignalingManager`].
pub(super) struct SignalingWiringInputs<'a> {
    pub(super) pool: &'a PgPool,
    pub(super) cfg: &'a GatewayConfig,
    pub(super) breakers: &'a ExternalCircuitBreakers,
    pub(super) rate_limiter: &'a Arc<RateLimitState>,
    pub(super) ws_hub: &'a Arc<WsHub>,
    pub(super) seq_allocator: &'a Arc<SeqAllocator<PgSeqStore>>,
    pub(super) conversations: &'a Arc<dyn ConversationsRepository>,
    pub(super) block_checker: Arc<dyn UserBlockChecker>,
    pub(super) clock: &'a Arc<dyn Clock>,
    pub(super) sfu: &'a SfuWiringBundle,
}

/// Builds the production [`PushDispatcher`] and P2P + SFU [`CallSignalingManager`] sharing
/// `ExternalCircuitBreakers`, `PgPushRepository`, `RateLimitState`, `WsHub`, `SeqAllocator`,
/// and `SfuRouterBackend`.
pub(super) fn build_push_and_signaling(
    inputs: SignalingWiringInputs<'_>,
) -> Result<(Arc<PushDispatcher>, Arc<CallSignalingManager>), AppError> {
    let push_repo = Arc::new(PgPushRepository::new(inputs.pool.clone()));
    let push = Arc::new(PushDispatcher::new(
        inputs.cfg.push.clone(),
        Arc::clone(&push_repo) as Arc<dyn PushTargetLookup>,
        push_repo as Arc<dyn BlockCheckPort>,
        inputs.breakers.clone(),
        Arc::clone(inputs.clock),
    )?);

    let room_checker: Arc<dyn DirectRoomChecker> = Arc::new(FacadeDirectRoomChecker::new(
        Arc::clone(inputs.conversations),
        inputs.block_checker,
    ));
    let rate_limiter: Arc<dyn CallRateLimiter> =
        Arc::clone(inputs.rate_limiter) as Arc<dyn CallRateLimiter>;
    let ws: Arc<dyn WsDeliverer> = Arc::new(WsHubDeliverer::new(Arc::clone(inputs.ws_hub)));
    let push_port: Arc<dyn PushPort> = Arc::clone(&push) as Arc<dyn PushPort>;
    let recorder: Arc<dyn CallEventRecorder> = Arc::new(SyncEngineCallEventRecorder::new(
        Arc::clone(inputs.seq_allocator),
    ));
    let sfu_invite_checker: Arc<dyn SfuInviteChecker> =
        Arc::new(PgSfuInviteChecker::new(inputs.pool.clone()));
    let sfu_deps = SfuUpgradeDeps::new(
        Arc::clone(&inputs.sfu.config),
        Arc::clone(&inputs.sfu.tracked_backend) as Arc<dyn SfuMediaBackend>,
        Arc::clone(&inputs.sfu.join_token_signer),
        Arc::new(inputs.sfu.token_verifier.clone()),
        sfu_invite_checker,
    );

    let call_signaling = Arc::new(
        CallSignalingManager::new(CallSignalingDeps::with_default_timeout(
            room_checker,
            rate_limiter,
            ws,
            push_port,
            recorder,
            Arc::clone(inputs.clock),
        ))
        .with_sfu(sfu_deps),
    );

    Ok((push, call_signaling))
}
