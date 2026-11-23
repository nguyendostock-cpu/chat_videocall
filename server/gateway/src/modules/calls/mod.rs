//! Calls REST VSA slice (`GET /api/v1/calls/ice-servers`, `POST /api/v1/calls/{call_id}/sfu-token`,
//! pure-Rust RFC 2104/3174 TURN HMAC-SHA1 & Ed25519 `CallJoinToken`; `US-018`, `US-025`, `US-037`).

mod domain;
mod handlers;
mod repo;
mod sfu_token;
mod turn_hmac;
mod types;

pub use domain::{build_ice_servers_response, is_forbidden_turn_peer_ip};
pub use handlers::{CallsState, get_ice_servers, issue_sfu_token, router};
pub use repo::{
    CallMembershipChecker, InMemoryCallMembershipChecker, PgCallMembershipChecker,
    SQL_CHECK_CALL_CONVERSATION_MEMBER,
};
pub use sfu_token::{
    CallJoinTokenSigner, SignCallJoinTokenParams, is_room_id_scoped_to_conversation,
    validate_sfu_token_request,
};
pub use turn_hmac::{hmac_sha1, sha1_digest, turn_hmac_sha1_base64};
pub use types::{
    CallMembershipInfo, DEFAULT_SFU_TOKEN_AUDIENCE, DEFAULT_SFU_TOKEN_ISSUER, IceServerEntry,
    IceServersResponse, IssueSfuTokenRequest, IssueSfuTokenResponse, MAX_CALL_ID_CHARS,
    MAX_ROOM_ID_CHARS, ValidatedSfuTokenInput,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "turn_hmac_tests.rs"]
mod turn_hmac_tests;
