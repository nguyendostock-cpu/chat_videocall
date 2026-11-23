//! Event and timer handlers for [`super::SfuSessionManager`].

use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use serde::Deserialize;

use crate::transport::{CoreErrorCode, TransportError};

use super::super::session_types::{
    P2P_UPGRADE_INVITE_TIMEOUT_MS, SfuControlActionKind, SfuEndReason, SfuMediaTrackKind,
    SfuParticipant, SfuRemoteProducer, SfuSessionEffect, SfuSessionPhase,
};
use super::super::{
    MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS, MAX_ACTIVE_SPEAKER_PRIORITY, MAX_SFU_PARTICIPANTS,
    RECONNECT_MEDIA_DEADLINE_MS,
};
use super::SfuSessionManager;
use super::session_transitions::{dedupe_non_empty, wrap_wire};

#[derive(Debug, Default, Deserialize)]
struct ProducerPayload {
    #[serde(default)]
    producer_id: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    source_kind: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ActiveSpeakersPayload {
    #[serde(default)]
    speaker_ids: Vec<String>,
    #[serde(default)]
    speakers: Vec<ActiveSpeakerItem>,
}

#[derive(Debug, Default, Deserialize)]
struct ActiveSpeakerItem {
    user_id: String,
}

impl SfuSessionManager {
    pub(super) fn handle_media_ready(
        &mut self,
        room_id: &str,
        now_ms: i64,
    ) -> Vec<SfuSessionEffect> {
        match self.phase {
            SfuSessionPhase::UpgradingFromP2p => self.complete_make_before_break(room_id, now_ms),
            SfuSessionPhase::Joining => {
                self.phase = SfuSessionPhase::Active;
                vec![SfuSessionEffect::StateChanged {
                    from: SfuSessionPhase::Joining,
                    to: SfuSessionPhase::Active,
                    room_id: Some(room_id.to_owned()),
                }]
            }
            SfuSessionPhase::ReconnectingMedia => self.complete_reconnect_media(room_id, now_ms),
            _ => Vec::new(),
        }
    }

    fn complete_make_before_break(&mut self, room_id: &str, now_ms: i64) -> Vec<SfuSessionEffect> {
        let elapsed = self
            .handoff_started_at_ms
            .map_or(0, |s| now_ms.saturating_sub(s).max(0));
        let limit = i64::try_from(MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS).unwrap_or(1_500);
        if elapsed > limit {
            return self.rollback_upgrade_to_p2p(
                CoreErrorCode::ServiceUnavailable,
                "make_before_break_handoff_timeout",
            );
        }
        self.handoff_started_at_ms = None;
        self.phase = SfuSessionPhase::Active;
        self.p2p_connection_active = false;
        let mut effects = Vec::new();
        if let Some(call_id) = self.p2p_call_id.clone() {
            effects.push(SfuSessionEffect::CloseLegacyP2pPeerConnection { call_id });
        }
        effects.push(SfuSessionEffect::StateChanged {
            from: SfuSessionPhase::UpgradingFromP2p,
            to: SfuSessionPhase::Active,
            room_id: Some(room_id.to_owned()),
        });
        effects
    }

    fn complete_reconnect_media(&mut self, room_id: &str, now_ms: i64) -> Vec<SfuSessionEffect> {
        let elapsed = self
            .reconnect_state
            .as_ref()
            .map_or(0, |r| now_ms.saturating_sub(r.started_at_ms).max(0));
        let deadline = i64::try_from(RECONNECT_MEDIA_DEADLINE_MS).unwrap_or(5_000);
        if elapsed > deadline {
            return self.end_sfu_session(
                room_id,
                SfuEndReason::ReconnectTimeout,
                Some(CoreErrorCode::ServiceUnavailable),
            );
        }
        self.reconnect_state = None;
        self.phase = SfuSessionPhase::Active;
        let elapsed_u64 = u64::try_from(elapsed).unwrap_or(0);
        vec![
            SfuSessionEffect::MediaReconnected {
                room_id: room_id.to_owned(),
                elapsed_ms: elapsed_u64,
            },
            SfuSessionEffect::StateChanged {
                from: SfuSessionPhase::ReconnectingMedia,
                to: SfuSessionPhase::Active,
                room_id: Some(room_id.to_owned()),
            },
        ]
    }

    pub(super) fn handle_peer_joined(
        &mut self,
        room_id: &str,
        peer_user_id: &str,
    ) -> Result<Vec<SfuSessionEffect>, TransportError> {
        let uid = peer_user_id.trim();
        if uid.is_empty() || self.participants.iter().any(|p| p.user_id == uid) {
            return Ok(Vec::new());
        }
        if self.participants.len() >= MAX_SFU_PARTICIPANTS {
            return Err(TransportError::new(
                CoreErrorCode::RoomCapacityReached,
                "SFU room reached max 16 participants",
            ));
        }
        self.participants.push(SfuParticipant {
            user_id: uid.to_owned(),
            can_publish: true,
            can_screen_share: true,
        });
        Ok(vec![SfuSessionEffect::ParticipantJoined {
            room_id: room_id.to_owned(),
            user_id: uid.to_owned(),
        }])
    }

    pub(super) fn handle_peer_left(
        &mut self,
        room_id: &str,
        peer_user_id: &str,
        kicked: bool,
    ) -> Vec<SfuSessionEffect> {
        let uid = peer_user_id.trim();
        if uid.is_empty() {
            return Vec::new();
        }
        self.participants.retain(|p| p.user_id != uid);
        self.active_speakers.retain(|id| id != uid);
        self.remote_producers.retain(|p| p.peer_user_id != uid);
        vec![SfuSessionEffect::ParticipantLeft {
            room_id: room_id.to_owned(),
            user_id: uid.to_owned(),
            kicked,
        }]
    }

    pub(super) fn handle_producer_event(
        &mut self,
        event: &proto::SfuEvent,
        active: bool,
    ) -> Vec<SfuSessionEffect> {
        let parsed =
            serde_json::from_slice::<ProducerPayload>(&event.json_payload).unwrap_or_default();
        let producer_id = parsed
            .producer_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("{}-media", event.peer_user_id));
        let kind =
            resolve_producer_track_kind(parsed.source_kind.as_deref(), parsed.kind.as_deref());
        let producer = SfuRemoteProducer {
            producer_id: producer_id.clone(),
            peer_user_id: event.peer_user_id.clone(),
            kind,
        };
        if active {
            if !self
                .remote_producers
                .iter()
                .any(|p| p.producer_id == producer_id)
            {
                self.remote_producers.push(producer.clone());
            }
        } else {
            self.remote_producers
                .retain(|p| p.producer_id != producer_id);
        }
        vec![SfuSessionEffect::RemoteProducerUpdated {
            room_id: event.room_id.clone(),
            producer,
            active,
        }]
    }

    pub(super) fn handle_active_speakers(
        &mut self,
        event: &proto::SfuEvent,
    ) -> Vec<SfuSessionEffect> {
        let parsed = serde_json::from_slice::<ActiveSpeakersPayload>(&event.json_payload)
            .unwrap_or_default();
        let raw_ids = if !parsed.speaker_ids.is_empty() {
            parsed.speaker_ids
        } else if !parsed.speakers.is_empty() {
            parsed.speakers.into_iter().map(|s| s.user_id).collect()
        } else if !event.peer_user_id.trim().is_empty() {
            vec![event.peer_user_id.clone()]
        } else {
            Vec::new()
        };
        let mut ids = dedupe_non_empty(raw_ids);
        ids.truncate(MAX_ACTIVE_SPEAKER_PRIORITY);
        self.active_speakers.clone_from(&ids);
        vec![SfuSessionEffect::ActiveSpeakersChanged {
            room_id: event.room_id.clone(),
            speaker_user_ids: ids,
        }]
    }

    pub(super) fn handle_peer_kicked(
        &mut self,
        room_id: &str,
        peer_user_id: &str,
    ) -> Vec<SfuSessionEffect> {
        let uid = peer_user_id.trim();
        if uid.is_empty() || uid == self.local_user_id {
            self.kicked = true;
            let mut effects = vec![SfuSessionEffect::KickedFromRoom {
                room_id: room_id.to_owned(),
            }];
            effects.extend(self.end_sfu_session(
                room_id,
                SfuEndReason::PeerKicked,
                Some(CoreErrorCode::Forbidden),
            ));
            return effects;
        }
        self.handle_peer_left(room_id, uid, true)
    }

    pub(super) fn tick_invite_timeout(&mut self, now_ms: i64) -> Vec<SfuSessionEffect> {
        let timeout = i64::try_from(P2P_UPGRADE_INVITE_TIMEOUT_MS).unwrap_or(45_000);
        let timed_out = self
            .invite_started_at_ms
            .is_some_and(|s| now_ms.saturating_sub(s) >= timeout);
        if !timed_out {
            return Vec::new();
        }
        self.rollback_upgrade_to_p2p(CoreErrorCode::Conflict, "third_party_invite_timeout")
    }

    pub(super) fn tick_make_before_break(&mut self, now_ms: i64) -> Vec<SfuSessionEffect> {
        let deadline = i64::try_from(MAKE_BEFORE_BREAK_MAX_AUDIO_GAP_MS).unwrap_or(1_500);
        let timed_out = self
            .handoff_started_at_ms
            .is_some_and(|s| now_ms.saturating_sub(s) > deadline);
        if !timed_out {
            return Vec::new();
        }
        self.rollback_upgrade_to_p2p(
            CoreErrorCode::ServiceUnavailable,
            "make_before_break_handoff_timeout",
        )
    }

    pub(super) fn tick_reconnect_media(&mut self, now_ms: i64) -> Vec<SfuSessionEffect> {
        let Some(room_id) = self.descriptor.as_ref().map(|d| d.room_id.clone()) else {
            return Vec::new();
        };
        let deadline = i64::try_from(RECONNECT_MEDIA_DEADLINE_MS).unwrap_or(5_000);
        let Some(rec) = self.reconnect_state.as_ref() else {
            return Vec::new();
        };
        if now_ms.saturating_sub(rec.started_at_ms) > deadline {
            return self.end_sfu_session(
                &room_id,
                SfuEndReason::ReconnectTimeout,
                Some(CoreErrorCode::ServiceUnavailable),
            );
        }
        if !rec.renegotiation_sent && now_ms >= rec.renegotiate_at_ms {
            let mut effects = Vec::new();
            self.emit_renegotiation(&room_id, now_ms, &mut effects);
            return effects;
        }
        Vec::new()
    }

    pub(super) fn emit_renegotiation(
        &mut self,
        room_id: &str,
        now_ms: i64,
        effects: &mut Vec<SfuSessionEffect>,
    ) {
        let Some(desc) = self.descriptor.as_ref() else {
            return;
        };
        if self.is_token_expired(now_ms) {
            effects.push(SfuSessionEffect::TokenRefreshRequired {
                room_id: room_id.to_owned(),
            });
            return;
        }
        if let Some(rec) = self.reconnect_state.as_mut() {
            rec.renegotiation_sent = true;
        }
        effects.push(SfuSessionEffect::OpenSfuTransport {
            room_id: room_id.to_owned(),
            signaling_endpoint: desc.signaling_endpoint.clone(),
            for_make_before_break: false,
        });
        let join_params = serde_json::json!({
            "device_id": self.local_device_id,
            "reconnect": true,
        })
        .to_string()
        .into_bytes();
        if let Ok(req) = self.build_control_request(SfuControlActionKind::Join, join_params, now_ms)
        {
            effects.push(wrap_wire(wire_payload::Body::SfuControlRequest(req)));
        }
    }
}

fn resolve_producer_track_kind(source_kind: Option<&str>, kind: Option<&str>) -> SfuMediaTrackKind {
    if let Some(src) = source_kind.map(|s| s.trim().to_ascii_lowercase()) {
        match src.as_str() {
            "screen_share" | "screenshare" | "screen" => return SfuMediaTrackKind::ScreenShare,
            "microphone" | "audio" => return SfuMediaTrackKind::Audio,
            "camera" => return SfuMediaTrackKind::Video,
            _ => {}
        }
    }
    match kind.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("audio") => SfuMediaTrackKind::Audio,
        Some("screen_share" | "screenshare" | "screen") => SfuMediaTrackKind::ScreenShare,
        _ => SfuMediaTrackKind::Video,
    }
}
