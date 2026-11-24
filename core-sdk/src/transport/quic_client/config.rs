//! Configuration struct for `quinn` QUIC transport sessions (`US-045`, `ADR-010`).

use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use chat_proto::v1 as proto;

use crate::secrets::SecretString;
use crate::transport::smart_heartbeat::{SmartHeartbeatConfig, SmartHeartbeatTracker};

use super::framing::{
    CAPABILITY_QUIC_WEBTRANSPORT, CAPABILITY_SMART_HEARTBEAT, QUIC_ALPN_PROTOCOL,
};
use super::tls::DEFAULT_QUIC_IDLE_TIMEOUT_SECS;

const DEFAULT_QUIC_CONNECT_TIMEOUT: Duration = Duration::from_millis(1_500);
const DEFAULT_QUIC_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_OUTBOUND_QUEUE_CAP: usize = 128;
const DEFAULT_EVENT_CHANNEL_CAP: usize = 256;

/// Configuration for opening a `quinn` QUIC session carrying length-prefixed `WireEnvelope` frames.
#[derive(Clone)]
pub struct QuicClientConfig {
    pub server_addr: SocketAddr,
    pub server_name: String,
    pub alpn_protocol: String,
    pub access_token: SecretString,
    pub device_id: String,
    pub platform: proto::Platform,
    pub app_version: String,
    pub supports_zstd: bool,
    pub capabilities: Vec<String>,
    pub enable_zero_rtt: bool,
    pub connect_timeout: Duration,
    pub idle_timeout: Duration,
    pub request_timeout: Duration,
    pub outbound_queue_capacity: usize,
    pub event_channel_capacity: usize,
    pub custom_root_certs_der: Vec<Vec<u8>>,
    pub session_store: Option<Arc<dyn rustls::client::ClientSessionStore>>,
    pub smart_heartbeat: Option<SmartHeartbeatConfig>,
    pub smart_heartbeat_tracker: Option<Arc<SmartHeartbeatTracker>>,
    pub network_profile_key: String,
}

impl fmt::Debug for QuicClientConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QuicClientConfig")
            .field("server_addr", &self.server_addr)
            .field("server_name", &self.server_name)
            .field("alpn_protocol", &self.alpn_protocol)
            .field("access_token", &"[REDACTED]")
            .field("device_id", &self.device_id)
            .field("platform", &self.platform)
            .field("app_version", &self.app_version)
            .field("enable_zero_rtt", &self.enable_zero_rtt)
            .field("connect_timeout", &self.connect_timeout)
            .field("network_profile_key", &self.network_profile_key)
            .finish_non_exhaustive()
    }
}

impl QuicClientConfig {
    /// Builds a default Phase 4 QUIC configuration with ALPN `chat-v1-quic`, `zstd`, and Mars heartbeat.
    #[must_use]
    pub fn new(
        server_addr: SocketAddr,
        server_name: impl Into<String>,
        access_token: SecretString,
        device_id: impl Into<String>,
        platform: proto::Platform,
        app_version: impl Into<String>,
    ) -> Self {
        Self {
            server_addr,
            server_name: server_name.into(),
            alpn_protocol: QUIC_ALPN_PROTOCOL.to_owned(),
            access_token,
            device_id: device_id.into(),
            platform,
            app_version: app_version.into(),
            supports_zstd: true,
            capabilities: vec![
                CAPABILITY_QUIC_WEBTRANSPORT.to_owned(),
                CAPABILITY_SMART_HEARTBEAT.to_owned(),
            ],
            enable_zero_rtt: true,
            connect_timeout: DEFAULT_QUIC_CONNECT_TIMEOUT,
            idle_timeout: Duration::from_secs(DEFAULT_QUIC_IDLE_TIMEOUT_SECS),
            request_timeout: DEFAULT_QUIC_REQUEST_TIMEOUT,
            outbound_queue_capacity: DEFAULT_OUTBOUND_QUEUE_CAP,
            event_channel_capacity: DEFAULT_EVENT_CHANNEL_CAP,
            custom_root_certs_der: Vec::new(),
            session_store: None,
            smart_heartbeat: None,
            smart_heartbeat_tracker: None,
            network_profile_key: "default".to_owned(),
        }
    }
}
