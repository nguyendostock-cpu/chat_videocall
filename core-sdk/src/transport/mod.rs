//! Network transport layer: `quinn` QUIC + WSS (`rustls`), HTTP/2 (`reqwest`), backoff,
//! ACK batching, Adaptive Heartbeat (`US-024`) & WeChat Mars Smart Heartbeat (`US-045`).

pub mod ack_batcher;
pub mod backoff;
pub mod errors;
pub mod http_client;
pub mod quic_client;
pub mod smart_heartbeat;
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
    ActiveCallsResponse, ActiveP2pCallResponse, ActiveSfuRoomResponse, AddMembersRequest,
    AuthConfigResponse, AuthSessionResponse, BlockUserRequest, BlockedUserResponse,
    BlockedUsersResponse, ChangePasswordRequest, CompleteMediaResponse, ConversationDetailResponse,
    ConversationMemberResponse, ConversationSummaryResponse, CreateConversationRequest,
    CreateInviteRequest, DeleteAccountRequest, DeviceInfoResponse, DeviceListResponse,
    DevicePrekeyBundleDto, DistributeSenderKeysRequest, DistributeSenderKeysResponse,
    FallbackSfuEndpoint, ForgotPasswordRequest, HttpClient, HttpClientConfig, IceServerResponse,
    IceServersResponse, InviteResponse, IssueSfuTokenRequest, IssueSfuTokenResponse,
    ListConversationsResponse, LoginRequest, MediaDownloadUrlResponse, MediaRegionEndpointDto,
    MediaRegionsResponse, MediaUsageScope, OneTimePrekeyDto, PendingSenderKeysResponse,
    PresignMediaUploadRequest, PresignMediaUploadResponse, ReceivedSenderKeyDistribution,
    RedeemInviteResponse, RefreshTokenRequest, RefreshTokenResponse, RegisterRequest,
    ReportAbuseRequest, ReportAbuseResponse, ResetPasswordRequest, SearchUsersResponse,
    SenderKeyDistributionItem, SignedPrekeyDto, TELEMETRY_CLIENT_EVENTS_PATH,
    UpdateConversationRequest, UpdateMemberRoleRequest, UpdateMyProfileRequest,
    UpdatePushTokensRequest, UploadPrekeyBundleRequest, UploadPrekeyBundleResponse,
    UserPrekeyBundleResponse, UserProfileResponse, validate_region_code,
};
pub use quic_client::{
    ActiveTransportHandle, CAPABILITY_E2EE_V1, CAPABILITY_QUIC_WEBTRANSPORT,
    CAPABILITY_SMART_HEARTBEAT, DEFAULT_QUIC_FALLBACK_DEADLINE_MS, DEFAULT_QUIC_HEAD_START_MS,
    DEFAULT_QUIC_IDLE_TIMEOUT_SECS, FallbackRaceAction, FallbackRacePolicy, QUIC_ALPN_PROTOCOL,
    QuicClientConfig, QuicClientHandle, RaceAttemptState, TransportAttemptStatus,
    TransportConnectDiagnostics, TransportConnectOutcome, TransportConnector, TransportMode,
    ZeroRttDecision, ZeroRttReplayGuard, decode_frame_length, encode_length_prefixed_frame,
    is_zero_rtt_safe_payload, read_framed_envelope, validate_zero_rtt_payload,
    write_framed_envelope,
};
pub use smart_heartbeat::{
    MARS_INITIAL_PROBE_SECS, MARS_MAX_INTERVAL_SECS, MARS_MAX_TRACKED_PROFILES,
    MARS_SAFE_FALLBACK_SECS, ProfileHeartbeatSnapshot, SmartHeartbeatAction, SmartHeartbeatConfig,
    SmartHeartbeatEngine, SmartHeartbeatPhase, SmartHeartbeatTracker,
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
