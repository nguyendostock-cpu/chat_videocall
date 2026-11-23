//! Viewport-aware SFU grid pagination (`4` Mobile / `9` Desktop), `250 ms` swipe debounce,
//! top-`4` Active Speaker & `ScreenShare` priority, `PAUSE_CONSUMER` while preserving Opus audio,
//! `Low180p` small-tile SVC selection, and `<= 1_200 kbps` up / `<= 1_500 kbps` down caps (`US-027`).

use std::collections::{BTreeMap, BTreeSet};

use crate::transport::{CoreErrorCode, TransportError};

use super::viewport_types::{RemoteMediaStream, ViewportControlAction, validate_debounce};
use super::{
    DEFAULT_VIEWPORT_DEBOUNCE_MS, MAX_ACTIVE_SPEAKER_PRIORITY, SfuBandwidthBudget,
    SfuViewportProfile, SvcLayerPreference, ViewportSubscriptionUpdate,
};

#[path = "viewport_planner.rs"]
mod viewport_planner;

/// Deterministic clock-injected Viewport & SVC controller (`US-027`).
#[derive(Debug, Clone)]
pub struct ViewportController {
    pub(super) room_id: String,
    pub(super) budget: SfuBandwidthBudget,
    pub(super) profile: SfuViewportProfile,
    pub(super) streams: Vec<RemoteMediaStream>,
    pub(super) active_speaker_ids: Vec<String>,
    pub(super) pinned_producer_id: Option<String>,
    pub(super) current_page: usize,
    pub(super) is_app_minimized: bool,
    pub(super) explicit_visible_ids: Option<Vec<String>>,
    pub(super) applied_paused: BTreeSet<String>,
    pub(super) applied_layers: BTreeMap<String, SvcLayerPreference>,
    pub(super) flush_at_ms: Option<i64>,
    pub(super) dirty: bool,
}

impl ViewportController {
    /// Creates a [`ViewportController`] with the canonical `250 ms` debounce window.
    #[must_use]
    pub fn new(room_id: impl Into<String>, profile: SfuViewportProfile) -> Self {
        Self {
            room_id: room_id.into(),
            budget: SfuBandwidthBudget::for_profile(profile),
            profile,
            streams: Vec::new(),
            active_speaker_ids: Vec::new(),
            pinned_producer_id: None,
            current_page: 0,
            is_app_minimized: false,
            explicit_visible_ids: None,
            applied_paused: BTreeSet::new(),
            applied_layers: BTreeMap::new(),
            flush_at_ms: None,
            dirty: false,
        }
    }

    /// Creates a [`ViewportController`] validating a custom debounce inside `200..=300 ms`.
    pub fn with_debounce_ms(
        room_id: impl Into<String>,
        profile: SfuViewportProfile,
        debounce_ms: u64,
    ) -> Result<Self, TransportError> {
        validate_debounce(debounce_ms)?;
        let mut ctrl = Self::new(room_id, profile);
        ctrl.budget.viewport_debounce_ms = debounce_ms;
        Ok(ctrl)
    }

    #[must_use]
    pub const fn budget(&self) -> SfuBandwidthBudget {
        self.budget
    }

    #[must_use]
    pub const fn debounce_ms(&self) -> u64 {
        self.budget.viewport_debounce_ms
    }

    #[must_use]
    pub const fn has_pending_flush(&self) -> bool {
        self.dirty
    }

    /// Switches viewport profile (`4` Mobile <-> `9` Desktop) and schedules debounced update.
    pub fn set_profile(&mut self, profile: SfuViewportProfile, now_ms: i64) {
        self.profile = profile;
        self.budget = SfuBandwidthBudget {
            viewport_debounce_ms: self.budget.viewport_debounce_ms,
            ..SfuBandwidthBudget::for_profile(profile)
        };
        self.schedule_flush(now_ms);
    }

    /// Registers or updates a remote audio, camera, or screen-share stream.
    pub fn upsert_stream(&mut self, stream: RemoteMediaStream, now_ms: i64) {
        if let Some(existing) = self
            .streams
            .iter_mut()
            .find(|s| s.producer_id == stream.producer_id)
        {
            *existing = stream;
        } else {
            self.streams.push(stream);
        }
        self.schedule_flush(now_ms);
    }

    /// Clears tracked remote streams and applied deltas (e.g. on `RECONNECT_MEDIA`) while
    /// preserving profile, minimization flag, and explicit visibility preferences.
    pub fn clear_streams(&mut self) {
        self.streams.clear();
        self.applied_paused.clear();
        self.applied_layers.clear();
        self.pinned_producer_id = None;
        self.dirty = false;
        self.flush_at_ms = None;
    }

    /// Removes a closed producer from viewport tracking.
    pub fn remove_producer(&mut self, producer_id: &str, now_ms: i64) {
        self.streams.retain(|s| s.producer_id != producer_id);
        self.applied_paused.remove(producer_id);
        self.applied_layers.remove(producer_id);
        if self.pinned_producer_id.as_deref() == Some(producer_id) {
            self.pinned_producer_id = None;
        }
        self.schedule_flush(now_ms);
    }

    /// Updates ordered `ACTIVE_SPEAKERS` user IDs (keeps top `4`) and schedules debounce.
    pub fn set_active_speakers(&mut self, speaker_user_ids: Vec<String>, now_ms: i64) {
        self.active_speaker_ids = speaker_user_ids
            .into_iter()
            .filter(|id| !id.trim().is_empty())
            .take(MAX_ACTIVE_SPEAKER_PRIORITY)
            .collect();
        self.schedule_flush(now_ms);
    }

    /// Pins or unpins a specific video/screen producer for high-layer focus.
    pub fn set_pinned_producer(&mut self, producer_id: Option<String>, now_ms: i64) {
        self.pinned_producer_id = producer_id;
        self.schedule_flush(now_ms);
    }

    /// Changes grid page index; rapid swiping resets the `250 ms` debounce timer to coalesce bursts.
    pub fn set_page(&mut self, page: usize, now_ms: i64) {
        self.explicit_visible_ids = None;
        self.current_page = page;
        self.schedule_flush(now_ms);
    }

    /// Toggles `is_app_minimized` (`true` pauses all video consumers while keeping Opus audio).
    pub fn set_app_minimized(&mut self, minimized: bool, now_ms: i64) {
        self.is_app_minimized = minimized;
        self.schedule_flush(now_ms);
    }

    /// Applies an explicit [`ViewportSubscriptionUpdate`] snapshot using its `debounce_ms` (`200..=300 ms`).
    pub fn queue_subscription_update(
        &mut self,
        update: ViewportSubscriptionUpdate,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        if update.room_id != self.room_id {
            return Err(TransportError::new(
                CoreErrorCode::Conflict,
                "viewport update room_id mismatch",
            ));
        }
        let debounce = if update.debounce_ms == 0 {
            DEFAULT_VIEWPORT_DEBOUNCE_MS
        } else {
            validate_debounce(update.debounce_ms)?;
            update.debounce_ms
        };
        self.budget.viewport_debounce_ms = debounce;
        self.active_speaker_ids = update
            .active_speaker_ids
            .into_iter()
            .take(MAX_ACTIVE_SPEAKER_PRIORITY)
            .collect();
        self.is_app_minimized = update.is_app_minimized;
        self.explicit_visible_ids = Some(update.visible_producer_ids);
        self.schedule_flush(now_ms);
        Ok(())
    }

    /// Polls for debounced delta actions; returns `None` until `250 ms` quiet window elapses.
    pub fn poll(&mut self, now_ms: i64) -> Option<Vec<ViewportControlAction>> {
        if !self.dirty || self.flush_at_ms.is_none_or(|due| now_ms < due) {
            return None;
        }
        Some(self.flush_now())
    }

    fn schedule_flush(&mut self, now_ms: i64) {
        let delay = i64::try_from(self.budget.viewport_debounce_ms).unwrap_or(250);
        self.dirty = true;
        self.flush_at_ms = Some(now_ms.saturating_add(delay));
    }
}

#[cfg(test)]
#[path = "viewport_tests.rs"]
mod tests;
