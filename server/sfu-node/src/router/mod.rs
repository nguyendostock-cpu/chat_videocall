//! Zero-Decryption UDP RTP/SRTP header parser & UDP port range skeleton (`ADR-009`).

use crate::backend::SfuError;

/// Minimum length in bytes of a fixed RFC 3550 RTP header.
pub const RTP_FIXED_HEADER_MIN_BYTES: usize = 12;
/// Standard RTP protocol version (`2`).
pub const RTP_VERSION_2: u8 = 2;
/// Default inclusive start of the SFU UDP media port range.
pub const DEFAULT_UDP_PORT_MIN: u16 = 40_000;
/// Default inclusive end of the SFU UDP media port range.
pub const DEFAULT_UDP_PORT_MAX: u16 = 49_999;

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

/// Parses the 12-byte RFC 3550 fixed RTP header without decrypting or copying payload bytes.
pub fn parse_rtp_fixed_header(packet: &[u8]) -> Result<RtpPacketHeaderView, SfuError> {
    let Some(&[b0, b1, seq0, seq1, ts0, ts1, ts2, ts3, s0, s1, s2, s3]) =
        packet.first_chunk::<RTP_FIXED_HEADER_MIN_BYTES>()
    else {
        return Err(SfuError::InvalidInput {
            message: "RTP packet shorter than 12 bytes".to_owned(),
        });
    };
    let version = b0 >> 6;
    if version != RTP_VERSION_2 {
        return Err(SfuError::InvalidInput {
            message: format!("unsupported RTP version {version}"),
        });
    }
    let csrc_count = b0 & 0x0F;
    let header_len_bytes = RTP_FIXED_HEADER_MIN_BYTES + usize::from(csrc_count) * 4;
    if packet.len() < header_len_bytes {
        return Err(SfuError::InvalidInput {
            message: "RTP packet truncated inside CSRC list".to_owned(),
        });
    }
    Ok(RtpPacketHeaderView {
        version,
        padding: (b0 & 0x20) != 0,
        extension: (b0 & 0x10) != 0,
        csrc_count,
        marker: (b1 & 0x80) != 0,
        payload_type: b1 & 0x7F,
        sequence_number: u16::from_be_bytes([seq0, seq1]),
        timestamp: u32::from_be_bytes([ts0, ts1, ts2, ts3]),
        ssrc: u32::from_be_bytes([s0, s1, s2, s3]),
        header_len_bytes,
    })
}
