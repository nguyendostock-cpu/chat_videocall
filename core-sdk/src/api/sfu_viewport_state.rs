//! Viewport debounce (`250 ms`), app-minimize pause, and Screen Share helpers for [`super::sfu_state::SfuRuntimeState`].

use std::sync::atomic::Ordering;

use chat_proto::v1 as proto;

use crate::sfu::{
    DEFAULT_VIEWPORT_DEBOUNCE_MS, RECONNECT_MEDIA_MAX_JITTER_MS, RemoteMediaStream,
    ScreenShareCloseReason, ScreenShareSource, ScreenShareState, ScreenShareStateMachine,
    SfuSessionPhase, SfuViewportProfile, ViewportController, ViewportSubscriptionUpdate,
};

use super::error::{CoreError, CoreErrorCode};
use super::sfu_media_sync::{ParsedProducerWire, SfuMediaTransportState, is_valid_uuid};
use super::sfu_state::{SfuEventOutcome, SfuRuntimeState};

pub(super) enum ReconnectMediaCompletion {
    NotPending,
    Completed { p2p_call_id: Option<String> },
}

impl SfuRuntimeState {
    pub(super) fn init_room_controllers(
        &self,
        call_id: &str,
        room_id: &str,
        profile: SfuViewportProfile,
    ) {
        self.viewport_generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut vp) = self.viewport.lock() {
            *vp = Some(ViewportController::new(room_id, profile));
        }
        if let Ok(mut ss) = self.screen_share.lock() {
            let mut machine = ScreenShareStateMachine::new(call_id, Some(room_id.to_owned()));
            machine.attach_room_id(room_id);
            *ss = Some(machine);
        }
        if let Ok(mut known) = self.known_producers.lock() {
            known.clear();
        }
        if let Ok(mut ms) = self.media_state.lock() {
            *ms = SfuMediaTransportState::default();
        }
    }

    pub(super) fn clear_room_controllers(&self) {
        self.viewport_generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut vp) = self.viewport.lock() {
            *vp = None;
        }
        if let Ok(mut ss) = self.screen_share.lock() {
            *ss = None;
        }
        if let Ok(mut known) = self.known_producers.lock() {
            known.clear();
        }
        if let Ok(mut ms) = self.media_state.lock() {
            *ms = SfuMediaTransportState::default();
        }
    }

    pub(super) fn queue_viewport_update(
        &self,
        room_id: &str,
        visible_producer_ids: Vec<String>,
        is_app_minimized: bool,
        profile: SfuViewportProfile,
        now_ms: i64,
    ) -> Result<u64, CoreError> {
        if self.is_kicked_room(room_id) {
            return Err(CoreError::from_code(CoreErrorCode::Forbidden));
        }
        let active_speakers = {
            let mgr = self
                .manager
                .lock()
                .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
            if mgr.descriptor().map(|d| d.room_id.as_str()) != Some(room_id) {
                return Err(CoreError::from_code(CoreErrorCode::Conflict));
            }
            mgr.active_speakers().to_vec()
        };
        {
            let mut vp_guard = self
                .viewport
                .lock()
                .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))?;
            let vc = vp_guard.get_or_insert_with(|| ViewportController::new(room_id, profile));
            vc.queue_subscription_update(
                ViewportSubscriptionUpdate {
                    room_id: room_id.to_owned(),
                    visible_producer_ids,
                    active_speaker_ids: active_speakers,
                    is_app_minimized,
                    debounce_ms: DEFAULT_VIEWPORT_DEBOUNCE_MS,
                },
                now_ms,
            )?;
        }
        Ok(self.viewport_generation.fetch_add(1, Ordering::AcqRel) + 1)
    }

    pub(super) fn flush_viewport_if_generation(
        &self,
        room_id: &str,
        expected_gen: u64,
    ) -> Vec<proto::SfuControlRequest> {
        if self.viewport_generation.load(Ordering::Acquire) != expected_gen
            || !self.has_matching_room(room_id)
        {
            return Vec::new();
        }
        let Ok(mut vp_guard) = self.viewport.lock() else {
            return Vec::new();
        };
        let Some(vc) = vp_guard.as_mut() else {
            return Vec::new();
        };
        vc.flush_now()
            .into_iter()
            .filter(|action| is_valid_uuid(action.consumer_id()))
            .map(|action| action.to_sfu_control_request(room_id))
            .collect()
    }

    pub(super) fn set_app_minimized_immediate(
        &self,
        minimized: bool,
        now_ms: i64,
    ) -> Option<Vec<proto::SfuControlRequest>> {
        let room_id = self.active_room_id()?;
        if !self.has_open_room() {
            return None;
        }
        self.viewport_generation.fetch_add(1, Ordering::AcqRel);
        let mut vp_guard = self.viewport.lock().ok()?;
        let vc = vp_guard.as_mut()?;
        vc.set_app_minimized(minimized, now_ms);
        Some(
            vc.flush_now()
                .into_iter()
                .filter(|action| is_valid_uuid(action.consumer_id()))
                .map(|action| action.to_sfu_control_request(&room_id))
                .collect(),
        )
    }

    pub(super) fn sync_screen_share_state(&self, active: bool) {
        let Ok(mut guard) = self.screen_share.lock() else {
            return;
        };
        let Some(ss) = guard.as_mut() else {
            return;
        };
        if active && ss.state() != ScreenShareState::Active {
            let room_id = self.active_room_id().unwrap_or_else(|| "screen".to_owned());
            let _ = ss.start_sharing(
                ScreenShareSource {
                    source_id: format!("screen-src-{room_id}"),
                    title: "Screen Share".to_owned(),
                    is_window: false,
                    dpi_scale_pct: 100,
                },
                format!("screen-prod-{room_id}"),
                12,
                450,
            );
        } else if !active && ss.state() == ScreenShareState::Active {
            let _ = ss.on_capture_source_closed(ScreenShareCloseReason::UserStopped);
        }
    }

    pub(super) fn upsert_consumed_stream(
        &self,
        room_id: &str,
        producer: &ParsedProducerWire,
        consumer_id: &str,
        now_ms: i64,
    ) {
        if !self.has_matching_room(room_id) || !is_valid_uuid(consumer_id) {
            return;
        }
        if let Ok(mut known) = self.known_producers.lock() {
            known.insert(producer.producer_id.clone());
        }
        if let Ok(mut vp_guard) = self.viewport.lock()
            && let Some(vc) = vp_guard.as_mut()
        {
            vc.upsert_stream(
                RemoteMediaStream {
                    consumer_id: consumer_id.to_owned(),
                    producer_id: producer.producer_id.clone(),
                    peer_user_id: producer.peer_user_id.clone(),
                    kind: producer.kind,
                },
                now_ms,
            );
        }
    }

    pub(super) fn prepare_media_state_for_reconnect(&self, room_id: &str) -> (bool, bool) {
        if !self.has_matching_room(room_id) {
            return (false, false);
        }
        let (had_send, had_screen) = if let Ok(mut ms) = self.media_state.lock() {
            let had_send = ms.send_transport.is_some() || ms.had_send_transport;
            let had_screen = ms.local_screen_producer_id.is_some();
            ms.recv_transport = None;
            ms.send_transport = None;
            ms.local_screen_producer_id = None;
            ms.consumers_by_producer.clear();
            (had_send, had_screen)
        } else {
            (false, false)
        };
        if let Ok(mut known) = self.known_producers.lock() {
            known.clear();
        }
        if let Ok(mut vp_guard) = self.viewport.lock()
            && let Some(vc) = vp_guard.as_mut()
        {
            vc.clear_streams();
        }
        (had_send, had_screen)
    }

    pub(super) fn complete_reconnect_media_if_pending(
        &self,
        room_id: &str,
        now_ms: i64,
    ) -> ReconnectMediaCompletion {
        let Ok(mut mgr) = self.manager.lock() else {
            return ReconnectMediaCompletion::NotPending;
        };
        if mgr.phase() != SfuSessionPhase::ReconnectingMedia
            || mgr.descriptor().map(|d| d.room_id.as_str()) != Some(room_id)
        {
            return ReconnectMediaCompletion::NotPending;
        }
        let synth_event = proto::SfuEvent {
            room_id: room_id.to_owned(),
            event_type: "MEDIA_READY".to_owned(),
            peer_user_id: String::new(),
            json_payload: Vec::new(),
        };
        if mgr.on_sfu_event(&synth_event, now_ms).is_err() {
            return ReconnectMediaCompletion::NotPending;
        }
        drop(mgr);
        let p2p_call_id = self.active_p2p_call_id.lock().ok().and_then(|g| g.clone());
        ReconnectMediaCompletion::Completed { p2p_call_id }
    }

    pub(super) fn apply_viewport_side_effects(
        &self,
        upper_event: &str,
        stream_info: Option<&ParsedProducerWire>,
        closed_producer_id: Option<&str>,
        active_speakers: Vec<String>,
        now_ms: i64,
    ) {
        let Ok(mut vp_guard) = self.viewport.lock() else {
            return;
        };
        let Some(vc) = vp_guard.as_mut() else {
            return;
        };
        match upper_event {
            "NEW_PRODUCER" => {
                if let Some(info) = stream_info
                    && let Some(cid) = info.consumer_id.as_deref()
                    && is_valid_uuid(cid)
                {
                    if let Ok(mut known) = self.known_producers.lock() {
                        known.insert(info.producer_id.clone());
                    }
                    vc.upsert_stream(
                        RemoteMediaStream {
                            consumer_id: cid.to_owned(),
                            producer_id: info.producer_id.clone(),
                            peer_user_id: info.peer_user_id.clone(),
                            kind: info.kind,
                        },
                        now_ms,
                    );
                }
            }
            "PRODUCER_CLOSED" => {
                if let Some(pid) = closed_producer_id {
                    if let Ok(mut known) = self.known_producers.lock() {
                        known.remove(pid);
                    }
                    if let Ok(mut ms) = self.media_state.lock() {
                        ms.consumers_by_producer.remove(pid);
                    }
                    vc.remove_producer(pid, now_ms);
                }
            }
            "ACTIVE_SPEAKERS" => {
                vc.set_active_speakers(active_speakers, now_ms);
            }
            _ => {}
        }
    }

    pub(super) fn apply_sfu_event(
        &self,
        event: &proto::SfuEvent,
        local_user_id: Option<&str>,
        stream_info: Option<&ParsedProducerWire>,
        closed_producer_id: Option<&str>,
        now_ms: i64,
    ) -> SfuEventOutcome {
        let mut out = SfuEventOutcome::default();
        let Ok(mut mgr) = self.manager.lock() else {
            return out;
        };
        if mgr.descriptor().map(|d| d.room_id.as_str()) != Some(event.room_id.as_str()) {
            return out;
        }
        out.room_matched = true;
        out.p2p_call_id = self.active_p2p_call_id.lock().ok().and_then(|g| g.clone());
        if mgr.on_sfu_event(event, now_ms).is_err() {
            return out;
        }
        let active_speakers = mgr.active_speakers().to_vec();
        let local_kicked = event.peer_user_id.trim().is_empty()
            || local_user_id.is_some_and(|u| u == event.peer_user_id.trim());
        drop(mgr);

        let upper = event.event_type.trim().to_ascii_uppercase();
        if upper == "PEER_KICKED" && local_kicked {
            out.local_kicked = true;
            if let Ok(mut kicked) = self.kicked_rooms.lock() {
                kicked.insert(event.room_id.clone());
            }
            self.clear_room_controllers();
            return out;
        }
        self.apply_viewport_side_effects(
            &upper,
            stream_info,
            closed_producer_id,
            active_speakers,
            now_ms,
        );
        out
    }

    pub(super) fn apply_reconnect_media(
        &self,
        msg: &proto::ReconnectMedia,
        now_ms: i64,
    ) -> Option<u64> {
        if self.is_kicked_room(&msg.room_id) {
            return None;
        }
        let mut mgr = self.manager.lock().ok()?;
        let _ = mgr.on_reconnect_media(msg, now_ms).ok()?;
        Some(u64::from(msg.jitter_ms).min(RECONNECT_MEDIA_MAX_JITTER_MS))
    }
}
