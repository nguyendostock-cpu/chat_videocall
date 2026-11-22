//! Network transport layer: WSS (`rustls`), HTTP/2 (`reqwest`), backoff & ACK batching.

pub mod ack_batcher;
pub mod backoff;
pub mod errors;
pub mod http_client;
pub mod types;
pub mod ws_client;

pub use ack_batcher::{
    AsyncReadAckBatcher, DEFAULT_BATCH_WINDOW_MS, MAX_BATCH_WINDOW_MS, MIN_BATCH_WINDOW_MS,
    ReadAckBatcher,
};
pub use backoff::{
    BackoffConfig, DEFAULT_INITIAL_BACKOFF, DEFAULT_JITTER_RATIO, DEFAULT_MAX_BACKOFF,
    ExponentialBackoff, compute_drain_reconnect_delay_ms,
    compute_drain_reconnect_delay_with_sample,
};
pub use errors::{CoreErrorCode, TransportError};
pub use http_client::{
    AddMembersRequest, AuthConfigResponse, AuthSessionResponse, BlockUserRequest,
    BlockedUserResponse, BlockedUsersResponse, ChangePasswordRequest, CompleteMediaResponse,
    ConversationDetailResponse, ConversationMemberResponse, ConversationSummaryResponse,
    CreateConversationRequest, CreateInviteRequest, DeviceInfoResponse, DeviceListResponse,
    ForgotPasswordRequest, HttpClient, HttpClientConfig, InviteResponse, ListConversationsResponse,
    LoginRequest, MediaDownloadUrlResponse, MediaUsageScope, PresignMediaUploadRequest,
    PresignMediaUploadResponse, RedeemInviteResponse, RefreshTokenRequest, RefreshTokenResponse,
    RegisterRequest, ResetPasswordRequest, SearchUsersResponse, UpdateConversationRequest,
    UpdateMemberRoleRequest, UpdateMyProfileRequest, UpdatePushTokensRequest, UserProfileResponse,
};
pub use types::{ConnectionState, MediaTransferState, SdkEvent, TimelineMarkerKind};
pub use ws_client::{
    CURRENT_PROTOCOL_VERSION, DecodedEnvelope, MAX_DECOMPRESSED_BYTES, MAX_WS_FRAME_BYTES,
    WsClientConfig, WsClientHandle, WsPushEvent, WsTransport, ZSTD_COMPRESS_THRESHOLD_BYTES,
    ZSTD_COMPRESSION_LEVEL, decode_envelope, decode_envelope_async, decompress_zstd_bounded,
    encode_envelope, encode_envelope_async,
};

#[cfg(test)]
mod tests;
