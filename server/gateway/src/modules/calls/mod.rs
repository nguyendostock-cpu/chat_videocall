//! Calls REST VSA slice (`GET /api/v1/calls/active`, `GET /api/v1/calls/regions`,
//! `GET /api/v1/calls/ice-servers`, `POST /api/v1/calls/{call_id}/sfu-token`, TURN IP-binding,
//! Geo-SFU failover & Ed25519 tokens).

mod active_calls_handler;
mod active_calls_repo;
mod domain;
mod handlers;
mod repo;
mod sfu_token;
mod turn_hmac;
mod types;

pub use active_calls_handler::{ActiveCallsDeps, ActiveCallsQueryPort, get_active_calls};
pub use active_calls_repo::{
    ActiveCallsMetadataRepo, InMemoryActiveCallsMetadataRepo, PgActiveCallsMetadataRepo,
    SQL_BATCH_VERIFY_ACTIVE_SFU_ROOMS, SQL_GET_CALL_PEER_DISPLAY_NAME,
};
pub use domain::{
    build_ice_servers_response, build_ice_servers_with_options, build_media_regions_response,
    is_forbidden_turn_peer_ip,
};
pub use handlers::{CallsState, get_ice_servers, issue_sfu_token, list_media_regions, router};
pub use repo::{
    CallMembershipChecker, InMemoryCallMembershipChecker, PgCallMembershipChecker,
    SQL_CHECK_CALL_CONVERSATION_MEMBER, load_media_region_endpoints,
};
pub use sfu_token::{
    CallJoinTokenSigner, SignCallJoinTokenParams, is_room_id_scoped_to_conversation,
    validate_sfu_token_request,
};
pub use turn_hmac::{hmac_sha1, sha1_digest, turn_hmac_sha1_base64};
pub use types::{
    ActiveCallsResponse, ActiveP2pCallDto, ActiveSfuConversationMeta, ActiveSfuRoomDto,
    CallMembershipInfo, DEFAULT_SFU_TOKEN_AUDIENCE, DEFAULT_SFU_TOKEN_ISSUER, FallbackSfuEndpoint,
    IceServerEntry, IceServersResponse, IssueSfuTokenRequest, IssueSfuTokenResponse,
    MAX_CALL_ID_CHARS, MAX_ROOM_ID_CHARS, MediaRegionEndpointDto, MediaRegionsResponse,
    RegionQuery, ValidatedSfuTokenInput,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "turn_hmac_tests.rs"]
mod turn_hmac_tests;
