//! Vertical Slice Architecture (VSA) HTTP/2 REST domain modules (`/api/v1/*`, `/healthz`, `/readyz`, `/metrics`).

use axum::Router;
use axum::extract::FromRef;

use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::real_ip::TrustedProxies;

pub mod auth;
pub mod blocks;
pub mod calls;
pub mod conversations;
pub mod devices;
pub mod e2ee;
pub mod invites;
pub mod media;
pub mod probes;
pub mod reports;
pub mod telemetry;
pub mod users;

/// Merges all `/api/v1/*` domain routers from the 11 REST VSA slices (`WP-09`, `WP-19a`, `WP-37`).
pub fn v1_router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    AuthJwtState: FromRef<S>,
    TrustedProxies: FromRef<S>,
    auth::AuthState: FromRef<S>,
    blocks::BlocksState: FromRef<S>,
    calls::CallsState: FromRef<S>,
    conversations::ConversationsState: FromRef<S>,
    devices::DevicesState: FromRef<S>,
    e2ee::E2eeState: FromRef<S>,
    invites::InvitesState: FromRef<S>,
    media::MediaState: FromRef<S>,
    reports::ReportsState: FromRef<S>,
    telemetry::TelemetryState: FromRef<S>,
    users::UsersState: FromRef<S>,
{
    Router::new()
        .merge(auth::router::<S>())
        .merge(devices::router::<S>())
        .merge(users::router::<S>())
        .merge(blocks::router::<S>())
        .merge(invites::router::<S>())
        .merge(conversations::router::<S>())
        .merge(media::router::<S>())
        .merge(calls::router::<S>())
        .merge(e2ee::router::<S>())
        .merge(telemetry::router::<S>())
        .merge(reports::router::<S>())
}

/// Public liveness & readiness router (`/healthz`, `/readyz`).
pub fn public_probes_router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    probes::ProbesState: FromRef<S>,
{
    probes::public_probes_router::<S>()
}

/// Internal loopback-only `OpenMetrics` router (`/metrics`).
pub fn metrics_router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    probes::ProbesState: FromRef<S>,
{
    probes::metrics_router::<S>()
}
