//! Pagination, SVC layer selection, and `<= 1_200 / 1_500 kbps` budget planner for [`super::ViewportController`].

use std::collections::{BTreeMap, BTreeSet};

use super::super::viewport_types::{
    OPUS_STREAM_KBPS, RemoteMediaStream, UplinkBandwidthPlan, ViewportControlAction,
    ViewportPlanSnapshot, ViewportTrackKind, layer_coordinates, layer_kbps, step_down_to_low,
    sum_video_kbps,
};
use super::super::{
    SCREEN_SHARE_MAX_BITRATE_KBPS, SCREEN_SHARE_MIN_BITRATE_KBPS, SFU_MAX_DOWNLOAD_KBPS,
    SFU_MAX_UPLOAD_KBPS, SvcLayerPreference,
};
use super::ViewportController;

impl ViewportController {
    /// Immediately computes and commits the minimal delta of `PAUSE_CONSUMER`/`RESUME_CONSUMER`/`SET_LAYERS`.
    pub fn flush_now(&mut self) -> Vec<ViewportControlAction> {
        self.dirty = false;
        self.flush_at_ms = None;
        let plan = self.current_plan();
        let mut actions = Vec::new();
        let visible_set: BTreeSet<&str> = plan
            .visible_video_producer_ids
            .iter()
            .map(String::as_str)
            .collect();
        let layer_map: BTreeMap<&str, SvcLayerPreference> = plan
            .selected_layers
            .iter()
            .map(|(id, l)| (id.as_str(), *l))
            .collect();

        for stream in &self.streams {
            if stream.kind == ViewportTrackKind::OpusAudio {
                self.applied_paused.remove(&stream.consumer_id);
                continue;
            }
            let should_pause = !visible_set.contains(stream.producer_id.as_str());
            let was_paused = self.applied_paused.contains(&stream.consumer_id);
            if should_pause {
                if !was_paused {
                    self.applied_paused.insert(stream.consumer_id.clone());
                    self.applied_layers.remove(&stream.consumer_id);
                    actions.push(ViewportControlAction::PauseConsumer {
                        consumer_id: stream.consumer_id.clone(),
                        producer_id: stream.producer_id.clone(),
                    });
                }
                continue;
            }
            if was_paused {
                self.applied_paused.remove(&stream.consumer_id);
                actions.push(ViewportControlAction::ResumeConsumer {
                    consumer_id: stream.consumer_id.clone(),
                    producer_id: stream.producer_id.clone(),
                });
            }
            if let Some(&target_layer) = layer_map.get(stream.producer_id.as_str())
                && self.applied_layers.get(&stream.consumer_id).copied() != Some(target_layer)
            {
                self.applied_layers
                    .insert(stream.consumer_id.clone(), target_layer);
                let (spatial, temporal) = layer_coordinates(target_layer);
                actions.push(ViewportControlAction::SetLayers {
                    consumer_id: stream.consumer_id.clone(),
                    producer_id: stream.producer_id.clone(),
                    layer: target_layer,
                    spatial,
                    temporal,
                });
            }
        }
        actions
    }

    /// Computes a local uplink bitrate budget guaranteed `<= 1_200 kbps` (`US-027`).
    #[must_use]
    pub fn compute_uplink_budget(
        &self,
        camera_enabled: bool,
        screen_share_active: bool,
        requested_screen_kbps: u32,
    ) -> UplinkBandwidthPlan {
        let cap = self.budget.max_upload_kbps.min(SFU_MAX_UPLOAD_KBPS);
        let opus_audio_kbps = OPUS_STREAM_KBPS.min(cap);
        let after_audio = cap.saturating_sub(opus_audio_kbps);
        let screen_share_kbps = if screen_share_active {
            requested_screen_kbps
                .clamp(SCREEN_SHARE_MIN_BITRATE_KBPS, SCREEN_SHARE_MAX_BITRATE_KBPS)
                .min(after_audio)
        } else {
            0
        };
        let after_screen = after_audio.saturating_sub(screen_share_kbps);
        let camera_kbps = if camera_enabled {
            let max_cam = if screen_share_active { 350 } else { 900 };
            after_screen.min(max_cam)
        } else {
            0
        };
        UplinkBandwidthPlan {
            opus_audio_kbps,
            camera_kbps,
            screen_share_kbps,
            total_upload_kbps: opus_audio_kbps + screen_share_kbps + camera_kbps,
        }
    }

    /// Evaluates paginated visible/paused tiles, preserved Opus audio, and `<= 1_500 kbps` downlink cap.
    #[must_use]
    pub fn current_plan(&self) -> ViewportPlanSnapshot {
        let page_size = self.profile.max_visible_tiles();
        let active_audio_consumer_ids: Vec<String> = self
            .streams
            .iter()
            .filter(|s| s.kind == ViewportTrackKind::OpusAudio)
            .map(|s| s.consumer_id.clone())
            .collect();
        let ordered_video = self.prioritized_video_streams();
        let total_pages = if ordered_video.is_empty() {
            1
        } else {
            ordered_video.len().div_ceil(page_size)
        };
        let clamped_page = self.current_page.min(total_pages.saturating_sub(1));
        let (candidate_visible, mut paused_video_producer_ids) =
            self.partition_visible_videos(&ordered_video, clamped_page, page_size);
        let audio_kbps = u32::try_from(active_audio_consumer_ids.len())
            .unwrap_or(16)
            .saturating_mul(OPUS_STREAM_KBPS);
        let (visible_video_producer_ids, selected_layers, estimated_download_kbps) = self
            .fit_download_budget(
                &candidate_visible,
                &mut paused_video_producer_ids,
                audio_kbps,
            );

        ViewportPlanSnapshot {
            room_id: self.room_id.clone(),
            profile: self.profile,
            page_size,
            current_page: clamped_page,
            total_pages,
            visible_video_producer_ids,
            paused_video_producer_ids,
            active_audio_consumer_ids,
            selected_layers,
            estimated_download_kbps,
            is_app_minimized: self.is_app_minimized,
        }
    }

    fn prioritized_video_streams(&self) -> Vec<&RemoteMediaStream> {
        let mut ranked: Vec<(u8, usize, &RemoteMediaStream)> = self
            .streams
            .iter()
            .filter(|s| s.kind != ViewportTrackKind::OpusAudio)
            .enumerate()
            .map(|(idx, stream)| (self.priority_rank(stream), idx, stream))
            .collect();
        ranked.sort_by_key(|(rank, idx, _)| (*rank, *idx));
        ranked.into_iter().map(|(_, _, stream)| stream).collect()
    }

    fn priority_rank(&self, stream: &RemoteMediaStream) -> u8 {
        if stream.kind == ViewportTrackKind::ScreenShare {
            return 0;
        }
        if self.pinned_producer_id.as_deref() == Some(stream.producer_id.as_str()) {
            return 1;
        }
        if let Some(pos) = self
            .active_speaker_ids
            .iter()
            .position(|uid| uid == &stream.peer_user_id)
        {
            return 2 + u8::try_from(pos).unwrap_or(3);
        }
        10
    }

    fn partition_visible_videos<'a>(
        &self,
        ordered_video: &[&'a RemoteMediaStream],
        clamped_page: usize,
        page_size: usize,
    ) -> (Vec<&'a RemoteMediaStream>, Vec<String>) {
        if self.is_app_minimized {
            let paused = ordered_video
                .iter()
                .map(|s| s.producer_id.clone())
                .collect();
            return (Vec::new(), paused);
        }
        if let Some(explicit) = self.explicit_visible_ids.as_ref() {
            return partition_explicit(ordered_video, explicit, page_size);
        }
        let start = clamped_page.saturating_mul(page_size);
        let end = start.saturating_add(page_size).min(ordered_video.len());
        let mut visible = Vec::new();
        let mut paused = Vec::new();
        for (idx, stream) in ordered_video.iter().enumerate() {
            if idx >= start && idx < end {
                visible.push(*stream);
            } else {
                paused.push(stream.producer_id.clone());
            }
        }
        (visible, paused)
    }

    fn fit_download_budget(
        &self,
        candidates: &[&RemoteMediaStream],
        paused_out: &mut Vec<String>,
        audio_kbps: u32,
    ) -> (Vec<String>, Vec<(String, SvcLayerPreference)>, u32) {
        let cap = self.budget.max_download_kbps.min(SFU_MAX_DOWNLOAD_KBPS);
        let mut active_layers: Vec<(String, SvcLayerPreference)> = candidates
            .iter()
            .map(|s| (s.producer_id.clone(), self.initial_layer_for(s)))
            .collect();
        let mut total_kbps = audio_kbps.saturating_add(sum_video_kbps(&active_layers));

        for idx in (0..active_layers.len()).rev() {
            if total_kbps <= cap {
                break;
            }
            if let Some((_, layer)) = active_layers.get_mut(idx) {
                while total_kbps > cap {
                    let next = step_down_to_low(*layer);
                    if next == *layer {
                        break;
                    }
                    total_kbps = total_kbps
                        .saturating_sub(layer_kbps(*layer))
                        .saturating_add(layer_kbps(next));
                    *layer = next;
                }
            }
        }
        while total_kbps > cap && !active_layers.is_empty() {
            if let Some((dropped_id, dropped_layer)) = active_layers.pop() {
                total_kbps = total_kbps.saturating_sub(layer_kbps(dropped_layer));
                paused_out.push(dropped_id);
            }
        }
        let visible_ids = active_layers.iter().map(|(id, _)| id.clone()).collect();
        (visible_ids, active_layers, total_kbps)
    }

    fn initial_layer_for(&self, stream: &RemoteMediaStream) -> SvcLayerPreference {
        if stream.kind == ViewportTrackKind::ScreenShare
            || self.pinned_producer_id.as_deref() == Some(stream.producer_id.as_str())
        {
            return SvcLayerPreference::High720p;
        }
        SvcLayerPreference::Low180p
    }
}

fn partition_explicit<'a>(
    ordered_video: &[&'a RemoteMediaStream],
    explicit: &[String],
    page_size: usize,
) -> (Vec<&'a RemoteMediaStream>, Vec<String>) {
    let mut visible = Vec::new();
    let mut paused = Vec::new();
    for stream in ordered_video {
        let requested = explicit.iter().any(|id| id == &stream.producer_id);
        if requested && visible.len() < page_size {
            visible.push(*stream);
        } else {
            paused.push(stream.producer_id.clone());
        }
    }
    (visible, paused)
}
