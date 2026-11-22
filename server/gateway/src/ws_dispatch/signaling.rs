//! Bounded in-memory P2P call signaling relay (`CallInvite`, `CallAnswer`, `CallReject`,
//! `CallHangup`, `CallIceCandidate`, etc.) routed over [`WsHub`] (`WP-09`).

use std::collections::HashMap;
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

use tracing::warn;
use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::modules::blocks::{UserBlockChecker, assert_direct_message_allowed};
use crate::modules::conversations::{ConversationTypeDto, ConversationsRepository};
use crate::ws::{AuthenticatedSession, FramePriority, WsHub};

/// Hard ceiling on concurrently tracked signaling sessions to protect VPS 2 GB RAM.
const MAX_ACTIVE_SIGNALING_CALLS: usize = 4_096;

#[derive(Debug, Clone)]
struct ActiveCallRoute {
    participants: Vec<Uuid>,
}

/// Thread-safe, bounded signaling table mapping `call_id -> participants`.
#[derive(Debug, Default)]
pub(super) struct CallSignalingTable {
    calls: RwLock<HashMap<String, ActiveCallRoute>>,
}

impl CallSignalingTable {
    pub(super) fn register(
        &self,
        call_id: String,
        participants: Vec<Uuid>,
    ) -> Result<(), AppError> {
        let mut guard = self.write_guard();
        if !guard.contains_key(&call_id) && guard.len() >= MAX_ACTIVE_SIGNALING_CALLS {
            return Err(AppError::RoomCapacityReached);
        }
        guard.insert(call_id, ActiveCallRoute { participants });
        Ok(())
    }

    pub(super) fn peers_for(&self, call_id: &str, actor_id: Uuid) -> Result<Vec<Uuid>, AppError> {
        let guard = self.read_guard();
        let route = guard.get(call_id).ok_or(AppError::NotFound)?;
        if !route.participants.contains(&actor_id) {
            return Err(AppError::Forbidden);
        }
        Ok(route
            .participants
            .iter()
            .copied()
            .filter(|&uid| uid != actor_id)
            .collect())
    }

    pub(super) fn remove(&self, call_id: &str) {
        self.write_guard().remove(call_id);
    }

    fn read_guard(&self) -> RwLockReadGuard<'_, HashMap<String, ActiveCallRoute>> {
        match self.calls.read() {
            Ok(g) => g,
            Err(poisoned) => {
                warn!(
                    service = "gateway",
                    "call signaling rwlock poisoned; recovering"
                );
                poisoned.into_inner()
            }
        }
    }

    fn write_guard(&self) -> RwLockWriteGuard<'_, HashMap<String, ActiveCallRoute>> {
        match self.calls.write() {
            Ok(g) => g,
            Err(poisoned) => {
                warn!(
                    service = "gateway",
                    "call signaling rwlock poisoned; recovering"
                );
                poisoned.into_inner()
            }
        }
    }
}

/// Validates and relays a `CallInvite` to conversation peers (checking RBAC + 1-1 blocks).
pub(super) async fn handle_call_invite(
    session: &AuthenticatedSession,
    mut invite: proto::CallInvite,
    conversations: &dyn ConversationsRepository,
    block_checker: &dyn UserBlockChecker,
    calls: &CallSignalingTable,
    hub: &WsHub,
    now_ms: i64,
) -> Result<Option<proto::WirePayload>, AppError> {
    if invite.call_id.trim().is_empty() {
        return Err(AppError::InvalidInput {
            message: "call_id must not be empty".to_owned(),
        });
    }
    let conv_id = Uuid::parse_str(&invite.conversation_id).map_err(|_| AppError::InvalidInput {
        message: "invalid conversation_id UUID".to_owned(),
    })?;
    let detail = conversations.get_detail(session.user_id, conv_id).await?;
    let participants: Vec<Uuid> = detail.members.iter().map(|m| m.user_id).collect();
    if detail.conv_type == ConversationTypeDto::Direct
        && let Some(&peer_id) = participants.iter().find(|&&uid| uid != session.user_id)
    {
        assert_direct_message_allowed(block_checker, session.user_id, peer_id).await?;
    }

    invite.caller_user_id = session.user_id.to_string();
    invite.caller_device_id = session.device_id.to_string();
    if invite.created_at_ms <= 0 {
        invite.created_at_ms = now_ms;
    }

    calls.register(invite.call_id.clone(), participants.clone())?;
    let peers: Vec<Uuid> = participants
        .into_iter()
        .filter(|&uid| uid != session.user_id)
        .collect();
    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::CallInvite(invite)),
    };
    let _ = hub.broadcast_to_users(&peers, &payload, FramePriority::Control);
    Ok(None)
}

/// Relays an in-call signaling frame (`CallRinging`, `CallAnswer`, `CallReject`, `CallCancel`,
/// `CallHangup`, `CallBusy`, `CallTimeout`, `CallIceCandidate`, `CallIceRestart`,
/// `CallMediaStateUpdate`) to active call peers.
pub(super) fn handle_active_call_signal(
    session: &AuthenticatedSession,
    body: wire_payload::Body,
    calls: &CallSignalingTable,
    hub: &WsHub,
) -> Result<Option<proto::WirePayload>, AppError> {
    let (call_id, terminates_call, is_answer) = {
        let (id, ends, ans) = inspect_call_signal(&body)?;
        (id.to_owned(), ends, ans)
    };
    let peers = calls.peers_for(&call_id, session.user_id)?;

    if is_answer {
        let suppressed = proto::WirePayload {
            body: Some(wire_payload::Body::CallAnsweredElsewhere(
                proto::CallAnsweredElsewhere {
                    call_id: call_id.clone(),
                    winning_device_id: session.device_id.to_string(),
                },
            )),
        };
        let _ = hub.send_to_user(session.user_id, &suppressed, FramePriority::Control);
    }

    let outbound = proto::WirePayload { body: Some(body) };
    let _ = hub.broadcast_to_users(&peers, &outbound, FramePriority::Control);

    if terminates_call {
        calls.remove(&call_id);
    }
    Ok(None)
}

fn inspect_call_signal(body: &wire_payload::Body) -> Result<(&str, bool, bool), AppError> {
    match body {
        wire_payload::Body::CallRinging(m) => Ok((&m.call_id, false, false)),
        wire_payload::Body::CallAnswer(m) => Ok((&m.call_id, false, true)),
        wire_payload::Body::CallReject(m) => Ok((&m.call_id, true, false)),
        wire_payload::Body::CallCancel(m) => Ok((&m.call_id, true, false)),
        wire_payload::Body::CallHangup(m) => Ok((&m.call_id, true, false)),
        wire_payload::Body::CallBusy(m) => Ok((&m.call_id, true, false)),
        wire_payload::Body::CallTimeout(m) => Ok((&m.call_id, true, false)),
        wire_payload::Body::CallIceCandidate(m) => Ok((&m.call_id, false, false)),
        wire_payload::Body::CallIceRestart(m) => Ok((&m.call_id, false, false)),
        wire_payload::Body::CallMediaStateUpdate(m) => Ok((&m.call_id, false, false)),
        _ => Err(AppError::InvalidInput {
            message: "unsupported signaling payload".to_owned(),
        }),
    }
}
