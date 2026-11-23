//! Imperative shell for SFU control forwarding (`SfuControlRequest` -> `SfuControlResponse`),
//! authorization, empty-room reaping, and SFU dependency resolution (`US-025`, `WP-24`).

use std::sync::{Arc, Mutex, MutexGuard};

use tracing::{debug, warn};
use uuid::Uuid;

use chat_common::config::SfuConfig;
use chat_common::error::{AppError, ErrorCode};
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sfu_node::{SfuControlAction, SfuControlEnvelope, SfuMediaBackend, SfuTokenVerifier};

use crate::modules::calls::CallJoinTokenSigner;
use crate::ws::AuthenticatedSession;

use super::CallSignalingManager;
use super::sfu_repo::SfuInviteChecker;
use super::sfu_types::{SfuUpgradeDeps, ValidatedSfuControl};
use super::sfu_upgrade::SfuUpgradeRegistry;

/// Thread-safe SFU runtime state owned by [`CallSignalingManager`].
#[derive(Debug, Default)]
pub(super) struct SfuSignalingContext {
    pub(super) deps: SfuUpgradeDeps,
    pub(super) registry: Mutex<SfuUpgradeRegistry>,
}

pub(super) struct ResolvedSfuUpgradeParts<'a> {
    pub(super) config: &'a Arc<SfuConfig>,
    pub(super) backend: &'a Arc<dyn SfuMediaBackend>,
    pub(super) signer: &'a Arc<CallJoinTokenSigner>,
    pub(super) invite_checker: &'a Option<Arc<dyn SfuInviteChecker>>,
}

impl CallSignalingManager {
    /// Attaches Phase 3 SFU dependencies for Make-Before-Break upgrades and group call control.
    #[must_use]
    pub fn with_sfu(mut self, sfu: SfuUpgradeDeps) -> Self {
        self.sfu.deps = sfu;
        self
    }

    /// Returns `true` if `call_id` currently has an active pending Make-Before-Break upgrade.
    #[must_use]
    pub fn has_pending_upgrade(&self, call_id: &str) -> bool {
        self.lock_sfu_registry().has_pending_upgrade(call_id)
    }

    /// Number of currently tracked active SFU rooms on the gateway.
    #[must_use]
    pub fn active_sfu_room_count(&self) -> usize {
        self.lock_sfu_registry().active_room_count()
    }

    /// Reaps SFU rooms that stayed `<= 1` participant past `empty_room_timeout_secs` (`60s`),
    /// releasing any linked P2P sessions that did not finish cutover (`BLK-G3-P3-03`).
    pub async fn reap_empty_sfu_rooms(&self) -> Result<Vec<String>, AppError> {
        let backend = self.require_sfu_backend()?;
        let now_unix_secs = self.deps.clock.now_unix_secs();
        let timeout_secs = self.sfu.deps.config.empty_room_timeout_secs.max(1);
        let reaped = backend
            .reap_empty_rooms(now_unix_secs, timeout_secs)
            .await
            .map_err(AppError::from)?;
        let released_p2p_ids: Vec<String> = {
            let mut sfu_reg = self.lock_sfu_registry();
            sfu_reg.prune_expired_revocations(now_unix_secs);
            reaped
                .iter()
                .filter_map(|room_id| sfu_reg.remove_room(room_id))
                .collect()
        };
        if !released_p2p_ids.is_empty() {
            let mut reg = self.lock_registry();
            for p2p_call_id in &released_p2p_ids {
                let _ = reg.release_upgraded_call(p2p_call_id);
            }
        }
        Ok(reaped)
    }

    /// Closes an SFU room cleanly and releases any linked P2P session (`BLK-G3-P3-03`).
    pub async fn close_sfu_room(&self, room_id: &str) -> Result<(), AppError> {
        let backend = self.require_sfu_backend()?;
        backend.close_room(room_id).await.map_err(AppError::from)?;
        let linked_p2p = self.lock_sfu_registry().remove_room(room_id);
        if let Some(p2p_call_id) = linked_p2p {
            let _ = self.lock_registry().release_upgraded_call(&p2p_call_id);
        }
        Ok(())
    }

    pub(super) async fn handle_sfu_control(
        &self,
        session: &AuthenticatedSession,
        raw: proto::SfuControlRequest,
    ) -> Result<Option<proto::WirePayload>, AppError> {
        let parsed = ValidatedSfuControl::parse(raw)?;
        let (backend, verifier) = self.require_sfu_control_parts()?;

        self.authorize_sfu_control(session, &parsed, verifier)?;

        let room_id = parsed.room_id.clone();
        let action = parsed.action;
        let outcome = backend
            .handle_control(SfuControlEnvelope {
                room_id: parsed.room_id,
                user_id: session.user_id,
                device_id: session.device_id,
                action,
                json_params: parsed.json_params,
            })
            .await
            .map_err(AppError::from)?;

        self.sync_room_membership_on_control(session, &room_id, action);
        let delivered = self.emit_sfu_events(&outcome.events);
        debug!(
            service = "gateway",
            room_id = %room_id,
            action = action.as_str(),
            delivered,
            "emitted SFU control events"
        );

        Ok(Some(proto::WirePayload {
            body: Some(wire_payload::Body::SfuControlResponse(
                proto::SfuControlResponse {
                    room_id: outcome.room_id,
                    action: outcome.action.as_str().to_owned(),
                    json_result: outcome.json_result,
                },
            )),
        }))
    }

    pub(super) fn require_sfu_upgrade_parts(
        &self,
    ) -> Result<ResolvedSfuUpgradeParts<'_>, AppError> {
        if !self.sfu.deps.config.enabled {
            return Err(AppError::ExternalUnavailable {
                service: "sfu_node",
            });
        }
        let backend = self
            .sfu
            .deps
            .backend
            .as_ref()
            .ok_or(AppError::ExternalUnavailable {
                service: "sfu_node",
            })?;
        let signer = self
            .sfu
            .deps
            .token_signer
            .as_ref()
            .ok_or(AppError::ExternalUnavailable {
                service: "sfu_token_signer",
            })?;
        Ok(ResolvedSfuUpgradeParts {
            config: &self.sfu.deps.config,
            backend,
            signer,
            invite_checker: &self.sfu.deps.invite_checker,
        })
    }

    pub(super) fn require_sfu_backend(&self) -> Result<&Arc<dyn SfuMediaBackend>, AppError> {
        if !self.sfu.deps.config.enabled {
            return Err(AppError::ExternalUnavailable {
                service: "sfu_node",
            });
        }
        self.sfu
            .deps
            .backend
            .as_ref()
            .ok_or(AppError::ExternalUnavailable {
                service: "sfu_node",
            })
    }

    pub(super) fn lock_sfu_registry(&self) -> MutexGuard<'_, SfuUpgradeRegistry> {
        match self.sfu.registry.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                warn!(
                    service = "gateway",
                    "SFU upgrade registry mutex poisoned; recovering"
                );
                poisoned.into_inner()
            }
        }
    }

    fn authorize_sfu_control(
        &self,
        session: &AuthenticatedSession,
        parsed: &ValidatedSfuControl,
        verifier: &SfuTokenVerifier,
    ) -> Result<(), AppError> {
        let now_unix_secs = self.deps.clock.now_unix_secs();
        let sfu_reg = self.lock_sfu_registry();
        if sfu_reg.is_kicked(&parsed.room_id, session.user_id, now_unix_secs) {
            return Err(AppError::Forbidden);
        }
        if parsed.action == SfuControlAction::Join {
            drop(sfu_reg);
            let token = parsed.call_join_token.as_ref().ok_or(AppError::Auth {
                code: ErrorCode::Unauthenticated,
            })?;
            let claims = verifier
                .verify_join_token(token.expose(), &parsed.room_id, now_unix_secs)
                .map_err(AppError::from)?;
            if claims.sub != session.user_id
                || (!claims.did.is_nil() && claims.did != session.device_id)
            {
                return Err(AppError::Forbidden);
            }
            return Ok(());
        }
        if !sfu_reg.is_joined(&parsed.room_id, session.user_id) {
            return Err(AppError::Forbidden);
        }
        Ok(())
    }

    fn sync_room_membership_on_control(
        &self,
        session: &AuthenticatedSession,
        room_id: &str,
        action: SfuControlAction,
    ) {
        let now_ms = self.deps.clock.now_unix_millis();
        let completed_p2p_call_id = {
            let mut sfu_reg = self.lock_sfu_registry();
            match action {
                SfuControlAction::Join => {
                    sfu_reg.record_join(
                        room_id,
                        Uuid::nil(),
                        session.user_id,
                        session.device_id,
                        now_ms,
                    );
                    sfu_reg.take_completed_cutover_p2p_call_id(room_id)
                }
                SfuControlAction::Leave => {
                    sfu_reg.record_leave(room_id, session.user_id);
                    None
                }
                _ => None,
            }
        };
        if let Some(p2p_call_id) = completed_p2p_call_id {
            let _ = self.lock_registry().release_upgraded_call(&p2p_call_id);
        }
    }

    fn require_sfu_control_parts(
        &self,
    ) -> Result<(&Arc<dyn SfuMediaBackend>, &Arc<SfuTokenVerifier>), AppError> {
        let backend = self.require_sfu_backend()?;
        let verifier =
            self.sfu
                .deps
                .token_verifier
                .as_ref()
                .ok_or(AppError::ExternalUnavailable {
                    service: "sfu_token_verifier",
                })?;
        Ok((backend, verifier))
    }
}
