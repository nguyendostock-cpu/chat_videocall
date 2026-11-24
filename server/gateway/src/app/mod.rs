//! Modular monolith application composition: routers, middleware, migrations & lifecycle (`WP-09`).

mod lifecycle;
mod phase4_lifecycle;
mod router;
mod routes_ops;
mod routes_v1;

pub use lifecycle::{RunningGateway, init_tracing, run_migrations, wait_for_shutdown_signal};
pub use router::{
    DEFAULT_JSON_BODY_BYTES, MAX_HTTP_BODY_BYTES, build_http_router, build_metrics_router,
};
pub use routes_ops::{metrics_ops_router, public_ops_router};
pub use routes_v1::v1_and_ws_router;

#[cfg(test)]
mod router_tests;
#[cfg(test)]
mod tests;
