//! Top-4 `ACTIVE_SPEAKERS` election from RFC 6464 audio levels (`US-027`).

use std::cmp::Ordering;
use std::collections::HashMap;

use uuid::Uuid;

use super::{ActiveSpeakerScore, MAX_ACTIVE_SPEAKERS};

/// Default hold window (`3s`) keeping recent speakers ranked before decaying.
pub const DEFAULT_SPEAKER_HOLD_WINDOW_MS: i64 = 3_000;
/// RFC 6464 digital silence `-dBov` value.
const RFC6464_SILENCE_DBOV: u8 = 127;

/// Elects up to `4` loudest active speakers within `hold_window_ms` of `now_ms`.
///
/// Lower `audio_level_dbov` indicates higher acoustic energy (`0 dBov` is loudest).
#[must_use]
pub fn elect_top_active_speakers(
    scores: &[ActiveSpeakerScore],
    now_ms: i64,
    hold_window_ms: i64,
) -> Vec<ActiveSpeakerScore> {
    let mut active: Vec<ActiveSpeakerScore> = scores
        .iter()
        .copied()
        .filter(|entry| {
            entry.voice_activity
                && entry.audio_level_dbov < RFC6464_SILENCE_DBOV
                && now_ms.saturating_sub(entry.last_active_ms) <= hold_window_ms.max(0)
        })
        .collect();

    active.sort_by(|a, b| {
        a.audio_level_dbov.cmp(&b.audio_level_dbov).then_with(|| {
            match b.last_active_ms.cmp(&a.last_active_ms) {
                Ordering::Equal => a.user_id.cmp(&b.user_id),
                other => other,
            }
        })
    });
    active.truncate(MAX_ACTIVE_SPEAKERS);
    active
}

/// Stateful per-room tracker retaining the freshest voiced energy sample per participant.
#[derive(Debug, Clone)]
pub struct ActiveSpeakerTracker {
    hold_window_ms: i64,
    samples: HashMap<Uuid, ActiveSpeakerScore>,
}

impl Default for ActiveSpeakerTracker {
    fn default() -> Self {
        Self::new(DEFAULT_SPEAKER_HOLD_WINDOW_MS)
    }
}

impl ActiveSpeakerTracker {
    /// Creates a new tracker with the specified active-speaker hold window in milliseconds.
    #[must_use]
    pub fn new(hold_window_ms: i64) -> Self {
        Self {
            hold_window_ms: hold_window_ms.max(0),
            samples: HashMap::new(),
        }
    }

    /// Records an RFC 6464 audio-level observation for `user_id`.
    ///
    /// Unvoiced frames (`voice_activity == false`) do not clobber a recent voiced sample until
    /// `hold_window_ms` naturally expires.
    pub fn observe_audio_level(
        &mut self,
        user_id: Uuid,
        audio_level_dbov: u8,
        voice_activity: bool,
        now_ms: i64,
    ) {
        let clamped_dbov = audio_level_dbov.min(RFC6464_SILENCE_DBOV);
        if voice_activity && clamped_dbov < RFC6464_SILENCE_DBOV {
            self.samples.insert(
                user_id,
                ActiveSpeakerScore {
                    user_id,
                    audio_level_dbov: clamped_dbov,
                    voice_activity: true,
                    last_active_ms: now_ms,
                },
            );
            return;
        }
        self.samples.entry(user_id).or_insert(ActiveSpeakerScore {
            user_id,
            audio_level_dbov: clamped_dbov,
            voice_activity: false,
            last_active_ms: now_ms,
        });
    }

    /// Removes a departed or kicked participant from speaker tracking.
    pub fn remove_peer(&mut self, user_id: Uuid) {
        self.samples.remove(&user_id);
    }

    /// Prunes expired silence entries and returns the current Top-4 active speakers.
    pub fn elect(&mut self, now_ms: i64) -> Vec<ActiveSpeakerScore> {
        let hold = self.hold_window_ms;
        self.samples
            .retain(|_, s| now_ms.saturating_sub(s.last_active_ms) <= hold);
        let snapshot: Vec<ActiveSpeakerScore> = self.samples.values().copied().collect();
        elect_top_active_speakers(&snapshot, now_ms, hold)
    }

    /// Returns `true` if `user_id` currently ranks inside the Top-4 active speakers at `now_ms`.
    #[must_use]
    pub fn is_active_speaker(&self, user_id: Uuid, now_ms: i64) -> bool {
        let snapshot: Vec<ActiveSpeakerScore> = self.samples.values().copied().collect();
        elect_top_active_speakers(&snapshot, now_ms, self.hold_window_ms)
            .iter()
            .any(|s| s.user_id == user_id)
    }
}
