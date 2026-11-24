//! Chat Gateway Modular Monolith library (`WP-09`).

pub mod admin_socket;
pub mod app;
pub mod audit;
pub mod circuit_breaker;
pub mod middleware;
pub mod modules;
pub mod push;
pub mod quic;
pub mod signaling;
pub mod state;
pub mod ws;
pub mod ws_dispatch;
