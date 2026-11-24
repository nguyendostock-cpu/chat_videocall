//! Typed JSON parameter and result codecs for the 9 `SfuControlAction` commands (`ADR-009`).

use std::net::{IpAddr, SocketAddr};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::backend::{SfuError, SfuLayerSelection};
use crate::router::TransportDirection;
use crate::svc::{SfuTrackSourceKind, ViewportVisibility};

/// Media kind declared in `PRODUCE` and `CONSUME` payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKindParam {
    Audio,
    Video,
}

/// JSON parameters accepted by `SfuControlAction::Join`.
#[derive(Debug, Clone, Deserialize)]
pub struct JoinRequestParams {
    #[serde(alias = "token")]
    pub call_join_token: String,
}

/// JSON parameters accepted by `SfuControlAction::CreateTransport`.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct CreateTransportParams {
    #[serde(default = "default_direction")]
    pub direction: TransportDirection,
}

impl Default for CreateTransportParams {
    fn default() -> Self {
        Self {
            direction: TransportDirection::Send,
        }
    }
}

/// JSON parameters accepted by `SfuControlAction::ConnectTransport`.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ConnectTransportParams {
    pub transport_id: Uuid,
    #[serde(default)]
    pub remote_addr: Option<SocketAddr>,
    #[serde(default)]
    pub remote_ip: Option<IpAddr>,
    #[serde(default)]
    pub remote_port: Option<u16>,
}

impl ConnectTransportParams {
    /// Resolves an optional remote UDP endpoint from `remote_addr` or `(remote_ip, remote_port)`.
    pub fn resolve_remote_addr(self) -> Result<Option<SocketAddr>, SfuError> {
        if let Some(addr) = self.remote_addr {
            return Ok(Some(addr));
        }
        match (self.remote_ip, self.remote_port) {
            (Some(ip), Some(port)) => Ok(Some(SocketAddr::new(ip, port))),
            (None, None) => Ok(None),
            _ => Err(SfuError::InvalidInput {
                message: "remote_ip and remote_port must both be provided together".to_owned(),
            }),
        }
    }
}

/// JSON parameters accepted by `SfuControlAction::Produce`.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ProduceParams {
    pub transport_id: Uuid,
    pub kind: MediaKindParam,
    #[serde(default)]
    pub ssrc: Option<u32>,
    #[serde(default = "default_source_kind")]
    pub source_kind: SfuTrackSourceKind,
}

/// JSON parameters accepted by `SfuControlAction::Consume`.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ConsumeParams {
    pub transport_id: Uuid,
    pub producer_id: Uuid,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub spatial: Option<u8>,
    #[serde(default)]
    pub temporal: Option<u8>,
}

/// JSON parameters accepted by `PAUSE_CONSUMER` and `RESUME_CONSUMER`.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ConsumerTargetParams {
    pub consumer_id: Uuid,
}

/// JSON parameters accepted by `SfuControlAction::CloseProducer` (`CLOSE_PRODUCER`, GĐ4).
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct CloseProducerParams {
    pub producer_id: Uuid,
}

/// JSON parameters accepted by `SfuControlAction::SetLayers`.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct SetLayersParams {
    pub consumer_id: Uuid,
    #[serde(default)]
    pub spatial: Option<u8>,
    #[serde(default)]
    pub temporal: Option<u8>,
    #[serde(default)]
    pub estimated_downlink_kbps: Option<u32>,
    #[serde(default)]
    pub visibility: Option<ViewportVisibility>,
    #[serde(default)]
    pub is_active_speaker: Option<bool>,
}

/// Hard upper bound on `json_params` payload size for SFU control commands (`SEC-G3-L02`).
pub const MAX_SFU_CONTROL_JSON_BYTES: usize = 16 * 1024;

/// Deserializes a required JSON control payload, mapping parse errors to `SfuError::InvalidInput`.
pub fn parse_json_required<T: DeserializeOwned>(raw: &[u8], action: &str) -> Result<T, SfuError> {
    if raw.len() > MAX_SFU_CONTROL_JSON_BYTES {
        return Err(SfuError::InvalidInput {
            message: format!(
                "{action} json_params exceeds max size ({MAX_SFU_CONTROL_JSON_BYTES} bytes)"
            ),
        });
    }
    if raw.is_empty() {
        return Err(SfuError::InvalidInput {
            message: format!("{action} requires non-empty json_params"),
        });
    }
    serde_json::from_slice(raw).map_err(|err| SfuError::InvalidInput {
        message: format!("invalid {action} json_params: {err}"),
    })
}

/// Deserializes an optional JSON control payload, returning `T::default()` when empty.
pub fn parse_json_or_default<T: DeserializeOwned + Default>(
    raw: &[u8],
    action: &str,
) -> Result<T, SfuError> {
    if raw.len() > MAX_SFU_CONTROL_JSON_BYTES {
        return Err(SfuError::InvalidInput {
            message: format!(
                "{action} json_params exceeds max size ({MAX_SFU_CONTROL_JSON_BYTES} bytes)"
            ),
        });
    }
    if raw.is_empty() {
        return Ok(T::default());
    }
    serde_json::from_slice(raw).map_err(|err| SfuError::InvalidInput {
        message: format!("invalid {action} json_params: {err}"),
    })
}

/// Serializes a control response or event payload to UTF-8 JSON bytes.
pub fn encode_json<T: Serialize>(value: &T) -> Result<Vec<u8>, SfuError> {
    serde_json::to_vec(value).map_err(|err| SfuError::Internal {
        message: format!("failed to serialize SFU payload: {err}"),
    })
}

const fn default_direction() -> TransportDirection {
    TransportDirection::Send
}

const fn default_source_kind() -> SfuTrackSourceKind {
    SfuTrackSourceKind::Camera
}

pub(super) fn compute_updated_consumer_layers(
    track_kind: SfuTrackSourceKind,
    current_layers: SfuLayerSelection,
    currently_paused: bool,
    params: SetLayersParams,
    is_active_speaker_override: bool,
) -> (SfuLayerSelection, bool, crate::svc::SvcLayerTier) {
    let has_bwe_inputs = params.estimated_downlink_kbps.is_some() || params.visibility.is_some();
    if has_bwe_inputs {
        let mut decision =
            crate::svc::compute_subscriber_svc_decision(crate::svc::SubscriberBweBudget {
                estimated_downlink_kbps: params.estimated_downlink_kbps.unwrap_or(1_500),
                visibility: params.visibility.unwrap_or(ViewportVisibility::Visible),
                track_kind,
                is_active_speaker: params
                    .is_active_speaker
                    .unwrap_or(is_active_speaker_override),
            });
        if let (Some(sp), Some(tp)) = (params.spatial, params.temporal) {
            decision =
                crate::svc::apply_requested_layer_cap(decision, SfuLayerSelection::clamped(sp, tp));
        }
        return (decision.layers, decision.pause_video, decision.tier);
    }
    let spatial = params.spatial.unwrap_or(current_layers.spatial);
    let temporal = params.temporal.unwrap_or(current_layers.temporal);
    let clamped = SfuLayerSelection::clamped(spatial, temporal);
    let tier = match clamped.spatial {
        0 => crate::svc::SvcLayerTier::Low180p,
        1 => crate::svc::SvcLayerTier::Medium360p,
        _ => crate::svc::SvcLayerTier::High720p,
    };
    (clamped, currently_paused, tier)
}
