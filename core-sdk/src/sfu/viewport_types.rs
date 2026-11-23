//! Types, actions, and bandwidth helpers for [`super::viewport::ViewportController`].

use chat_proto::v1 as proto;
use serde_json::json;

use crate::transport::{CoreErrorCode, TransportError};

use super::session_types::SfuControlActionKind;
use super::{
    MAX_VIEWPORT_DEBOUNCE_MS, MIN_VIEWPORT_DEBOUNCE_MS, SCREEN_SHARE_DOWNLINK_KBPS_CAP,
    SfuViewportProfile, SvcLayerPreference,
};

pub(super) const OPUS_STREAM_KBPS: u32 = 24;
const SVC_LOW_180P_KBPS: u32 = 120;
const SVC_MEDIUM_360P_KBPS: u32 = 320;
const SVC_HIGH_720P_KBPS: u32 = 750;

/// Track kind managed by [`super::viewport::ViewportController`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewportTrackKind {
    OpusAudio,
    CameraVideo,
    ScreenShare,
}

/// Remote producer/consumer entry registered with [`super::viewport::ViewportController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMediaStream {
    pub consumer_id: String,
    pub producer_id: String,
    pub peer_user_id: String,
    pub kind: ViewportTrackKind,
}

/// SFU control-plane delta command generated after debounce coalescing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewportControlAction {
    PauseConsumer {
        consumer_id: String,
        producer_id: String,
    },
    ResumeConsumer {
        consumer_id: String,
        producer_id: String,
    },
    SetLayers {
        consumer_id: String,
        producer_id: String,
        layer: SvcLayerPreference,
        spatial: u8,
        temporal: u8,
    },
}

impl ViewportControlAction {
    /// Returns the target consumer identifier for this control action.
    #[must_use]
    pub fn consumer_id(&self) -> &str {
        match self {
            Self::PauseConsumer { consumer_id, .. }
            | Self::ResumeConsumer { consumer_id, .. }
            | Self::SetLayers { consumer_id, .. } => consumer_id,
        }
    }

    /// Converts this viewport decision into a wire `SfuControlRequest`.
    #[must_use]
    pub fn to_sfu_control_request(&self, room_id: &str) -> proto::SfuControlRequest {
        let (action, params) = match self {
            Self::PauseConsumer {
                consumer_id,
                producer_id,
            } => (
                SfuControlActionKind::PauseConsumer,
                json!({ "consumer_id": consumer_id, "producer_id": producer_id }),
            ),
            Self::ResumeConsumer {
                consumer_id,
                producer_id,
            } => (
                SfuControlActionKind::ResumeConsumer,
                json!({ "consumer_id": consumer_id, "producer_id": producer_id }),
            ),
            Self::SetLayers {
                consumer_id,
                producer_id,
                spatial,
                temporal,
                ..
            } => (
                SfuControlActionKind::SetLayers,
                json!({
                    "consumer_id": consumer_id,
                    "producer_id": producer_id,
                    "spatial": spatial,
                    "temporal": temporal,
                }),
            ),
        };
        proto::SfuControlRequest {
            room_id: room_id.to_owned(),
            action: action.as_wire_str().to_owned(),
            call_join_token: String::new(),
            json_params: params.to_string().into_bytes(),
        }
    }
}

/// Local uplink bitrate budget allocation guaranteed `<= 1_200 kbps`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UplinkBandwidthPlan {
    pub opus_audio_kbps: u32,
    pub camera_kbps: u32,
    pub screen_share_kbps: u32,
    pub total_upload_kbps: u32,
}

/// Paginated viewport snapshot showing visible/paused tiles, preserved audio, and bandwidth totals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewportPlanSnapshot {
    pub room_id: String,
    pub profile: SfuViewportProfile,
    pub page_size: usize,
    pub current_page: usize,
    pub total_pages: usize,
    pub visible_video_producer_ids: Vec<String>,
    pub paused_video_producer_ids: Vec<String>,
    pub active_audio_consumer_ids: Vec<String>,
    pub selected_layers: Vec<(String, SvcLayerPreference)>,
    pub estimated_download_kbps: u32,
    pub is_app_minimized: bool,
}

pub(super) fn validate_debounce(ms: u64) -> Result<(), TransportError> {
    if !(MIN_VIEWPORT_DEBOUNCE_MS..=MAX_VIEWPORT_DEBOUNCE_MS).contains(&ms) {
        return Err(TransportError::new(
            CoreErrorCode::InvalidInput,
            "viewport debounce must be within 200..=300 ms",
        ));
    }
    Ok(())
}

pub(super) const fn layer_coordinates(layer: SvcLayerPreference) -> (u8, u8) {
    match layer {
        SvcLayerPreference::AudioOnly | SvcLayerPreference::Low180p => (0, 1),
        SvcLayerPreference::Medium360p => (1, 2),
        SvcLayerPreference::High720p => (2, 2),
    }
}

pub(super) const fn layer_kbps(layer: SvcLayerPreference) -> u32 {
    match layer {
        SvcLayerPreference::AudioOnly => 0,
        SvcLayerPreference::Low180p => SVC_LOW_180P_KBPS,
        SvcLayerPreference::Medium360p => SVC_MEDIUM_360P_KBPS,
        SvcLayerPreference::High720p => {
            if SVC_HIGH_720P_KBPS < SCREEN_SHARE_DOWNLINK_KBPS_CAP {
                SVC_HIGH_720P_KBPS
            } else {
                SCREEN_SHARE_DOWNLINK_KBPS_CAP
            }
        }
    }
}

pub(super) const fn step_down_to_low(layer: SvcLayerPreference) -> SvcLayerPreference {
    match layer {
        SvcLayerPreference::High720p => SvcLayerPreference::Medium360p,
        SvcLayerPreference::Medium360p
        | SvcLayerPreference::Low180p
        | SvcLayerPreference::AudioOnly => SvcLayerPreference::Low180p,
    }
}

pub(super) fn sum_video_kbps(layers: &[(String, SvcLayerPreference)]) -> u32 {
    layers
        .iter()
        .map(|(_, l)| layer_kbps(*l))
        .fold(0_u32, u32::saturating_add)
}
