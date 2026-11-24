//! Zero-Decryption UDP RTP/SRTP header parser & real `tokio::net::UdpSocket` forwarding pool
//! (`ADR-009`, `WP-23`).

mod rtp_parser;
mod sdp_metadata;
mod udp_forwarding;
mod udp_pool;
mod udp_routes;

use crate::backend::{SfuError, SfuLayerSelection};

pub use rtp_parser::{parse_rtp_fixed_header, parse_rtp_packet_metadata};
pub use sdp_metadata::{
    MAX_SDP_BYTES, MAX_SDP_LINES, MAX_SDP_MEDIA_SECTIONS, SdpExtmapEntry, SdpMediaKind,
    SdpMediaSection, SdpMetadataView, parse_sdp_metadata,
};
pub use udp_pool::{
    AllocatedTransport, ForwardingPoolCounters, TransportDirection, UdpForwardingPool,
};

/// Minimum length in bytes of a fixed RFC 3550 RTP header.
pub const RTP_FIXED_HEADER_MIN_BYTES: usize = 12;
/// Standard RTP protocol version (`2`).
pub const RTP_VERSION_2: u8 = 2;
/// Default inclusive start of the SFU UDP media port range.
pub const DEFAULT_UDP_PORT_MIN: u16 = 40_000;
/// Default inclusive end of the SFU UDP media port range.
pub const DEFAULT_UDP_PORT_MAX: u16 = 49_999;
/// RFC 8285 one-byte header extension profile identifier.
pub const RFC8285_ONE_BYTE_PROFILE: u16 = 0xBEDE;
/// RFC 8285 two-byte header extension profile mask (`0x1000..=0x100F`).
pub const RFC8285_TWO_BYTE_PROFILE_MASK: u16 = 0xFFF0;
/// RFC 8285 two-byte header extension profile prefix.
pub const RFC8285_TWO_BYTE_PROFILE_PREFIX: u16 = 0x1000;
/// Default RFC 8285 extension ID mapped to RFC 6464 client-to-mixer Audio-Level.
pub const DEFAULT_AUDIO_LEVEL_EXT_ID: u8 = 1;
/// Default RFC 8285 extension ID mapped to RFC 9626 Frame Marking / SVC descriptor.
pub const DEFAULT_SVC_EXT_ID: u8 = 2;

/// Negotiated RFC 8285 header extension IDs inspected without decrypting SRTP payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RtpExtensionMapping {
    pub audio_level_ext_id: Option<u8>,
    pub svc_ext_id: Option<u8>,
}

impl Default for RtpExtensionMapping {
    fn default() -> Self {
        Self {
            audio_level_ext_id: Some(DEFAULT_AUDIO_LEVEL_EXT_ID),
            svc_ext_id: Some(DEFAULT_SVC_EXT_ID),
        }
    }
}

/// Parsed RFC 3550 RTP fixed header metadata (SRTP payload stays opaque / encrypted).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RtpPacketHeaderView {
    pub version: u8,
    pub padding: bool,
    pub extension: bool,
    pub csrc_count: u8,
    pub marker: bool,
    pub payload_type: u8,
    pub sequence_number: u16,
    pub timestamp: u32,
    pub ssrc: u32,
    pub header_len_bytes: usize,
}

/// Parsed RFC 6464 Audio-Level extension (`V` voice activity bit + 7-bit `-dBov`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RtpAudioLevelExtension {
    pub voice_activity: bool,
    pub audio_level_dbov: u8,
}

/// Parsed RFC 9626 / SVC layer metadata (`spatial: 0..=2`, `temporal: 0..=2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SvcHeaderDescriptor {
    pub layers: SfuLayerSelection,
    pub is_keyframe: bool,
    pub start_of_frame: bool,
    pub end_of_frame: bool,
    pub tl0_pic_idx: Option<u8>,
}

/// Full unencrypted RTP header view extracted prior to verbatim SRTP forwarding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtpMetadataView {
    pub fixed: RtpPacketHeaderView,
    pub csrcs: Vec<u32>,
    pub extension_profile: Option<u16>,
    pub audio_level: Option<RtpAudioLevelExtension>,
    pub svc_descriptor: Option<SvcHeaderDescriptor>,
    pub total_header_len_bytes: usize,
    pub payload_len_bytes: usize,
}

/// Validated inclusive UDP port range allocated for SFU transports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UdpPortRange {
    pub min_port: u16,
    pub max_port: u16,
}

impl Default for UdpPortRange {
    fn default() -> Self {
        Self {
            min_port: DEFAULT_UDP_PORT_MIN,
            max_port: DEFAULT_UDP_PORT_MAX,
        }
    }
}

impl UdpPortRange {
    /// Builds a validated inclusive port range (`min_port <= max_port`).
    pub fn new(min_port: u16, max_port: u16) -> Result<Self, SfuError> {
        if min_port > max_port {
            return Err(SfuError::InvalidInput {
                message: format!("udp_port_min ({min_port}) must be <= udp_port_max ({max_port})"),
            });
        }
        Ok(Self { min_port, max_port })
    }

    /// Ephemeral OS-assigned port range (`:0`) for automated integration tests.
    #[must_use]
    pub const fn ephemeral() -> Self {
        Self {
            min_port: 0,
            max_port: 0,
        }
    }

    /// Number of ports available in the inclusive range.
    #[must_use]
    pub const fn len(self) -> usize {
        (self.max_port - self.min_port) as usize + 1
    }

    /// Always returns `false` since `min_port <= max_port`.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests;
