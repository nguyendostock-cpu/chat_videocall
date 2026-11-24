//! Public `/api/v1/*` REST and Binary WebSocket (`/v1/ws`, `/ws`) route composition (`WP-09`).

use std::sync::Arc;

use axum::Router;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{FromRef, State};
use axum::response::IntoResponse;
use axum::routing::get;

use crate::middleware::{AuthJwtState, TrustedProxies};
use crate::modules::{
    auth::AuthState, blocks::BlocksState, calls::CallsState, conversations::ConversationsState,
    devices::DevicesState, e2ee::E2eeState, invites::InvitesState, media::MediaState,
    reports::ReportsState, telemetry::TelemetryState, users::UsersState, v1_router,
};
use crate::ws::{WsSessionDeps, upgrade_ws_connection};

/// Composes all `/api/v1/*` domain routes plus Binary WebSocket upgrade endpoints (`/v1/ws`, `/ws`).
pub fn v1_and_ws_router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    AuthJwtState: FromRef<S>,
    TrustedProxies: FromRef<S>,
    AuthState: FromRef<S>,
    BlocksState: FromRef<S>,
    CallsState: FromRef<S>,
    ConversationsState: FromRef<S>,
    DevicesState: FromRef<S>,
    E2eeState: FromRef<S>,
    InvitesState: FromRef<S>,
    MediaState: FromRef<S>,
    ReportsState: FromRef<S>,
    TelemetryState: FromRef<S>,
    UsersState: FromRef<S>,
    Arc<WsSessionDeps>: FromRef<S>,
{
    v1_router::<S>()
        .route("/v1/ws", get(ws_upgrade_handler))
        .route("/ws", get(ws_upgrade_handler))
}

async fn ws_upgrade_handler(
    ws: WebSocketUpgrade,
    State(deps): State<Arc<WsSessionDeps>>,
) -> impl IntoResponse {
    upgrade_ws_connection(ws, deps)
}
