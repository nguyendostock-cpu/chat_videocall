//! Network transport layer: WSS (`rustls`), HTTP/2 (`reqwest`), backoff, ACK batching & Adaptive Heartbeat.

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
    CreateConversationRequest, CreateInviteRequest, DeleteAccountRequest, DeviceInfoResponse,
    DeviceListResponse, ForgotPasswordRequest, HttpClient, HttpClientConfig, IceServerResponse,
    IceServersResponse, InviteResponse, ListConversationsResponse, LoginRequest,
    MediaDownloadUrlResponse, MediaUsageScope, PresignMediaUploadRequest,
    PresignMediaUploadResponse, RedeemInviteResponse, RefreshTokenRequest, RefreshTokenResponse,
    RegisterRequest, ReportAbuseRequest, ReportAbuseResponse, ResetPasswordRequest,
    SearchUsersResponse, UpdateConversationRequest, UpdateMemberRoleRequest,
    UpdateMyProfileRequest, UpdatePushTokensRequest, UserProfileResponse,
};
pub use types::{ConnectionState, MediaTransferState, SdkEvent, TimelineMarkerKind};
pub use ws_client::{
    ADAPTIVE_FOREGROUND_DEFAULT_SECS, ADAPTIVE_FOREGROUND_MAX_SECS, ADAPTIVE_FOREGROUND_MIN_SECS,
    ADAPTIVE_MAX_PONG_TIMEOUT_SECS, ADAPTIVE_MIN_STEP_DOWN_SECS, AdaptiveHeartbeatConfig,
    AdaptiveHeartbeatEngine, AdaptiveHeartbeatTracker, BACKGROUND_GRACE_DEFAULT_SECS,
    BACKGROUND_GRACE_MAX_SECS, BACKGROUND_GRACE_MIN_SECS, CURRENT_PROTOCOL_VERSION,
    DecodedEnvelope, HeartbeatAction, MAX_DECOMPRESSED_BYTES, MAX_WS_FRAME_BYTES, WsClientConfig,
    WsClientHandle, WsLifecycleState, WsPushEvent, WsTransport, ZSTD_COMPRESS_THRESHOLD_BYTES,
    ZSTD_COMPRESSION_LEVEL, compute_step_down_interval, decode_envelope, decode_envelope_async,
    decompress_zstd_bounded, encode_envelope, encode_envelope_async,
};

#[cfg(test)]
mod tests;
