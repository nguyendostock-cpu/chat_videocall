//! Configuration options for [`SfuRouterBackend`] (`ADR-009`, `WP-23`).

use std::net::{IpAddr, Ipv4Addr};

use chat_common::config::SfuConfig;

use crate::room::{DEFAULT_SFU_WORKERS, RoomCapacityPolicy};
use crate::router::{RtpExtensionMapping, UdpPortRange};

use super::SfuError;

pub(super) const DEFAULT_SPEAKER_HOLD_MS: i64 = 3_000;

/// Configuration options for [`super::SfuRouterBackend`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SfuRouterOptions {
    pub capacity: RoomCapacityPolicy,
    pub worker_count: usize,
    pub udp_ports: UdpPortRange,
    pub bind_ip: IpAddr,
    pub announced_ip: String,
    pub extension_mapping: RtpExtensionMapping,
    pub speaker_hold_window_ms: i64,
}

impl Default for SfuRouterOptions {
    fn default() -> Self {
        Self {
            capacity: RoomCapacityPolicy::default(),
            worker_count: DEFAULT_SFU_WORKERS,
            udp_ports: UdpPortRange::default(),
            bind_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            announced_ip: "127.0.0.1".to_owned(),
            extension_mapping: RtpExtensionMapping::default(),
            speaker_hold_window_ms: DEFAULT_SPEAKER_HOLD_MS,
        }
    }
}

impl SfuRouterOptions {
    /// Ephemeral `:0` UDP socket configuration intended for automated integration tests.
    #[must_use]
    pub fn ephemeral_for_tests() -> Self {
        Self {
            udp_ports: UdpPortRange::ephemeral(),
            ..Self::default()
        }
    }

    /// Converts validated [`SfuConfig`] into [`SfuRouterOptions`].
    pub fn from_sfu_config(cfg: &SfuConfig) -> Result<Self, SfuError> {
        cfg.validate().map_err(|err| SfuError::InvalidInput {
            message: err.client_message(),
        })?;
        let bind_ip = cfg
            .announced_ip
            .parse::<IpAddr>()
            .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        Ok(Self {
            capacity: RoomCapacityPolicy {
                max_rooms: cfg.max_rooms,
                max_participants_per_room: cfg.max_participants_per_room,
                empty_room_timeout_secs: cfg.empty_room_timeout_secs,
            },
            worker_count: cfg.worker_count,
            udp_ports: UdpPortRange::new(cfg.udp_port_min, cfg.udp_port_max)?,
            bind_ip,
            announced_ip: cfg.announced_ip.clone(),
            extension_mapping: RtpExtensionMapping::default(),
            speaker_hold_window_ms: DEFAULT_SPEAKER_HOLD_MS,
        })
    }
}
