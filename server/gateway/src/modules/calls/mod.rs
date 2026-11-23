//! Calls REST VSA slice (`GET /api/v1/calls/ice-servers`, pure-Rust RFC 2104/3174 TURN
//! HMAC-SHA1 credential minting & SSRF peer IP guard; `US-018`, `US-037`, `WP-14`).

mod domain;
mod handlers;
mod turn_hmac;
mod types;

pub use domain::{build_ice_servers_response, is_forbidden_turn_peer_ip};
pub use handlers::{CallsState, get_ice_servers, router};
pub use turn_hmac::{hmac_sha1, sha1_digest, turn_hmac_sha1_base64};
pub use types::{IceServerEntry, IceServersResponse};

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "turn_hmac_tests.rs"]
mod turn_hmac_tests;
