//! Pure wire-JSON parsers and UUID validators for SFU `JOIN`, `NEW_PRODUCER`, `PRODUCER_CLOSED`,
//! `CONSUME`, and `PAUSE_CONSUMER`/`RESUME_CONSUMER`/`SET_LAYERS` (`BLK-G3-P3-02`, `MED-G3-P3-01`).

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::sfu::ViewportTrackKind;

#[derive(Debug, Clone)]
pub(super) struct ParsedProducerWire {
    pub(super) producer_id: String,
    pub(super) peer_user_id: String,
    pub(super) consumer_id: Option<String>,
    pub(super) kind: ViewportTrackKind,
}

#[derive(Debug, Default, Deserialize)]
struct ProducerWireJson {
    #[serde(default)]
    producer_id: Option<String>,
    #[serde(default)]
    consumer_id: Option<String>,
    #[serde(default)]
    user_id: Option<String>,
    #[serde(default)]
    producer_user_id: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    track_kind: Option<String>,
    #[serde(default)]
    source_kind: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct JoinResultProducersJson {
    #[serde(default)]
    active_producers: Vec<ProducerWireJson>,
}

#[must_use]
pub(super) fn is_valid_uuid(raw: &str) -> bool {
    Uuid::parse_str(raw.trim()).is_ok()
}

#[must_use]
pub(super) fn has_valid_uuid_consumer_id(json_params: &str) -> bool {
    extract_json_str(json_params, "consumer_id").is_some_and(|cid| is_valid_uuid(&cid))
}

#[must_use]
pub(super) fn parse_producer_json(
    raw: &[u8],
    fallback_peer_user_id: &str,
) -> Option<ParsedProducerWire> {
    let parsed: ProducerWireJson = serde_json::from_slice(raw).ok()?;
    into_parsed_producer(parsed, fallback_peer_user_id)
}

#[must_use]
pub(super) fn parse_active_producers_json(raw: &[u8]) -> Vec<ParsedProducerWire> {
    let Ok(parsed) = serde_json::from_slice::<JoinResultProducersJson>(raw) else {
        return Vec::new();
    };
    parsed
        .active_producers
        .into_iter()
        .filter_map(|item| into_parsed_producer(item, ""))
        .collect()
}

#[must_use]
pub(super) fn is_recv_direction(json_params: &str) -> bool {
    extract_json_str(json_params, "direction")
        .is_some_and(|d| d.trim().eq_ignore_ascii_case("recv"))
}

#[must_use]
pub(super) fn extract_json_str(raw: &str, key: &str) -> Option<String> {
    let val: Value = serde_json::from_str(raw).ok()?;
    val.get(key)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

#[must_use]
pub(super) fn extract_control_result_text(resp: proto::WirePayload) -> String {
    match resp.body {
        Some(wire_payload::Body::SfuControlResponse(ctrl)) => {
            let text = String::from_utf8_lossy(&ctrl.json_result).into_owned();
            if text.is_empty() {
                "{}".to_owned()
            } else {
                text
            }
        }
        _ => "{}".to_owned(),
    }
}

fn into_parsed_producer(
    parsed: ProducerWireJson,
    fallback_peer_user_id: &str,
) -> Option<ParsedProducerWire> {
    let pid = parsed
        .producer_id
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())?;
    let peer = parsed
        .user_id
        .or(parsed.producer_user_id)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_peer_user_id.trim().to_owned());
    let consumer_id = parsed
        .consumer_id
        .map(|s| s.trim().to_owned())
        .filter(|s| is_valid_uuid(s));
    let kind = resolve_viewport_track_kind(
        parsed.source_kind.as_deref(),
        parsed.kind.as_deref(),
        parsed.track_kind.as_deref(),
    );
    Some(ParsedProducerWire {
        producer_id: pid,
        peer_user_id: peer,
        consumer_id,
        kind,
    })
}

fn resolve_viewport_track_kind(
    source_kind: Option<&str>,
    kind: Option<&str>,
    track_kind: Option<&str>,
) -> ViewportTrackKind {
    if let Some(src) = source_kind.map(|s| s.trim().to_ascii_lowercase()) {
        match src.as_str() {
            "screen_share" | "screenshare" | "screen" => return ViewportTrackKind::ScreenShare,
            "microphone" | "audio" | "opus" | "opus_audio" => return ViewportTrackKind::OpusAudio,
            "camera" => return ViewportTrackKind::CameraVideo,
            _ => {}
        }
    }
    match kind
        .or(track_kind)
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("audio" | "opus" | "opus_audio") => ViewportTrackKind::OpusAudio,
        Some("screen" | "screen_share" | "screenshare") => ViewportTrackKind::ScreenShare,
        _ => ViewportTrackKind::CameraVideo,
    }
}
