//! Cross-OS Screen Share state machine (`contentHint="detail"`, `5..=15 fps`, `200..=800 kbps`,
//! clean `onCaptureSourceClosed` / OS stop recovery without dropping the call, `US-028`, `US-029`).

use crate::transport::{CoreErrorCode, TransportError};

use super::{
    SCREEN_SHARE_CONTENT_HINT, SCREEN_SHARE_MAX_BITRATE_KBPS, SCREEN_SHARE_MAX_FPS,
    SCREEN_SHARE_MIN_BITRATE_KBPS, SCREEN_SHARE_MIN_FPS,
};

/// Lifecycle state of local screen sharing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenShareState {
    Idle,
    PreflightBlocked,
    AwaitingSystemPicker,
    Active,
}

/// OS permission / portal preflight block reason (`US-028`, `US-029`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenShareBlockReason {
    MacosTccDenied,
    LinuxPortalUnavailable,
    AndroidProjectionDenied,
    PermissionDenied,
}

/// Reason a screen share session stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenShareCloseReason {
    UserStopped,
    CaptureSourceClosed,
    OsSystemStopped,
    PortalCanceled,
}

/// Selected display or window source descriptor (including Windows Per-Monitor DPI %).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenShareSource {
    pub source_id: String,
    pub title: String,
    pub is_window: bool,
    pub dpi_scale_pct: u16,
}

/// Concrete WebRTC screen-share encoding profile clamped to `detail` / `5..=15 fps` / `200..=800 kbps`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenShareEncodingConfig {
    pub content_hint: String,
    pub target_fps: u8,
    pub min_fps: u8,
    pub max_fps: u8,
    pub target_bitrate_kbps: u32,
    pub min_bitrate_kbps: u32,
    pub max_bitrate_kbps: u32,
}

impl Default for ScreenShareEncodingConfig {
    fn default() -> Self {
        Self::clamped(12, 450)
    }
}

impl ScreenShareEncodingConfig {
    /// Builds a validated screen-share encoding profile clamped to `5..=15 fps` and `200..=800 kbps`.
    #[must_use]
    pub fn clamped(target_fps: u8, target_bitrate_kbps: u32) -> Self {
        Self {
            content_hint: SCREEN_SHARE_CONTENT_HINT.to_owned(),
            target_fps: target_fps.clamp(SCREEN_SHARE_MIN_FPS, SCREEN_SHARE_MAX_FPS),
            min_fps: SCREEN_SHARE_MIN_FPS,
            max_fps: SCREEN_SHARE_MAX_FPS,
            target_bitrate_kbps: target_bitrate_kbps
                .clamp(SCREEN_SHARE_MIN_BITRATE_KBPS, SCREEN_SHARE_MAX_BITRATE_KBPS),
            min_bitrate_kbps: SCREEN_SHARE_MIN_BITRATE_KBPS,
            max_bitrate_kbps: SCREEN_SHARE_MAX_BITRATE_KBPS,
        }
    }

    /// Computes crisp-text encoding settings for current uplink BWE and static-content state.
    #[must_use]
    pub fn for_network(available_uplink_kbps: u32, is_static_content: bool) -> Self {
        let fps = if available_uplink_kbps < 350 || is_static_content {
            SCREEN_SHARE_MIN_FPS
        } else if available_uplink_kbps >= 700 {
            SCREEN_SHARE_MAX_FPS
        } else {
            10
        };
        let bitrate = if is_static_content {
            available_uplink_kbps.min(500)
        } else {
            available_uplink_kbps
        };
        Self::clamped(fps, bitrate)
    }
}

/// Side effect emitted by [`ScreenShareStateMachine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenShareEffect {
    RequestSystemPicker {
        platform_hint: String,
    },
    ShowPermissionGuide {
        reason: ScreenShareBlockReason,
    },
    ApplyTrackEncoding {
        producer_id: Option<String>,
        encoding: ScreenShareEncodingConfig,
    },
    StartNativeCapture {
        source: ScreenShareSource,
        encoding: ScreenShareEncodingConfig,
    },
    StopNativeCapture {
        source_id: String,
    },
    CloseSfuScreenProducer {
        room_id: Option<String>,
        producer_id: String,
    },
    BroadcastCallMediaState {
        call_id: String,
        screen_share_active: bool,
    },
    NotifyRoomShareEnded {
        call_id: String,
        room_id: Option<String>,
        source_id: String,
        reason: ScreenShareCloseReason,
        keep_call_active: bool,
    },
}

/// Deterministic screen-share FSM enforcing crisp text bounds and call-safe source closure (`US-028`, `US-029`).
#[derive(Debug, Clone)]
pub struct ScreenShareStateMachine {
    call_id: String,
    room_id: Option<String>,
    state: ScreenShareState,
    active_source: Option<ScreenShareSource>,
    producer_id: Option<String>,
    encoding: ScreenShareEncodingConfig,
    call_remains_active: bool,
}

impl ScreenShareStateMachine {
    /// Creates a new [`ScreenShareStateMachine`] bound to an active call / optional SFU room.
    #[must_use]
    pub fn new(call_id: impl Into<String>, room_id: Option<String>) -> Self {
        Self {
            call_id: call_id.into(),
            room_id,
            state: ScreenShareState::Idle,
            active_source: None,
            producer_id: None,
            encoding: ScreenShareEncodingConfig::default(),
            call_remains_active: true,
        }
    }

    #[must_use]
    pub const fn state(&self) -> ScreenShareState {
        self.state
    }

    #[must_use]
    pub const fn active_source(&self) -> Option<&ScreenShareSource> {
        self.active_source.as_ref()
    }

    #[must_use]
    pub const fn encoding(&self) -> &ScreenShareEncodingConfig {
        &self.encoding
    }

    #[must_use]
    pub const fn call_remains_active(&self) -> bool {
        self.call_remains_active
    }

    /// Updates bound SFU `room_id` after Make-Before-Break P2P->SFU upgrade completes.
    pub fn attach_room_id(&mut self, room_id: impl Into<String>) {
        self.room_id = Some(room_id.into());
    }

    /// Initiates asynchronous OS screen picker (Wayland `PipeWire` Portal / Android `MediaProjection`).
    pub fn begin_system_picker(
        &mut self,
        platform_hint: impl Into<String>,
    ) -> Result<Vec<ScreenShareEffect>, TransportError> {
        if self.state == ScreenShareState::Active {
            return Err(TransportError::new(
                CoreErrorCode::Conflict,
                "screen share is already active",
            ));
        }
        self.state = ScreenShareState::AwaitingSystemPicker;
        Ok(vec![ScreenShareEffect::RequestSystemPicker {
            platform_hint: platform_hint.into(),
        }])
    }

    /// Handles preflight failure (e.g. macOS TCC denied, missing Wayland Portal) without dropping the call.
    pub fn on_preflight_blocked(
        &mut self,
        reason: ScreenShareBlockReason,
    ) -> Vec<ScreenShareEffect> {
        self.state = ScreenShareState::PreflightBlocked;
        self.active_source = None;
        self.producer_id = None;
        self.call_remains_active = true;
        vec![ScreenShareEffect::ShowPermissionGuide { reason }]
    }

    /// Handles user cancelling the OS Portal / `MediaProjection` dialog cleanly.
    pub fn on_portal_canceled(&mut self) -> Vec<ScreenShareEffect> {
        self.state = ScreenShareState::Idle;
        self.active_source = None;
        self.producer_id = None;
        self.call_remains_active = true;
        Vec::new()
    }

    /// Starts screen sharing with enforced `contentHint="detail"`, `5..=15 fps`, `200..=800 kbps`.
    pub fn start_sharing(
        &mut self,
        source: ScreenShareSource,
        producer_id: impl Into<String>,
        requested_fps: u8,
        requested_bitrate_kbps: u32,
    ) -> Result<Vec<ScreenShareEffect>, TransportError> {
        let producer_id = producer_id.into();
        if source.source_id.trim().is_empty() || producer_id.trim().is_empty() {
            return Err(TransportError::new(
                CoreErrorCode::InvalidInput,
                "source_id and producer_id are required to start screen sharing",
            ));
        }
        let encoding = ScreenShareEncodingConfig::clamped(requested_fps, requested_bitrate_kbps);
        self.encoding = encoding.clone();
        self.active_source = Some(source.clone());
        self.producer_id = Some(producer_id.clone());
        self.state = ScreenShareState::Active;
        self.call_remains_active = true;
        Ok(vec![
            ScreenShareEffect::ApplyTrackEncoding {
                producer_id: Some(producer_id),
                encoding: encoding.clone(),
            },
            ScreenShareEffect::StartNativeCapture { source, encoding },
            ScreenShareEffect::BroadcastCallMediaState {
                call_id: self.call_id.clone(),
                screen_share_active: true,
            },
        ])
    }

    /// Adapts fps (`5..=15`) and bitrate (`200..=800`) to uplink BWE while keeping `contentHint="detail"`.
    pub fn adapt_network(
        &mut self,
        available_uplink_kbps: u32,
        is_static_content: bool,
    ) -> Vec<ScreenShareEffect> {
        let encoding =
            ScreenShareEncodingConfig::for_network(available_uplink_kbps, is_static_content);
        self.encoding = encoding.clone();
        if self.state != ScreenShareState::Active {
            return Vec::new();
        }
        vec![ScreenShareEffect::ApplyTrackEncoding {
            producer_id: self.producer_id.clone(),
            encoding,
        }]
    }

    /// Handles `onCaptureSourceClosed` or OS stop: cleanly tears down sharing and notifies room
    /// while keeping the call active (`US-028` AC#4).
    pub fn on_capture_source_closed(
        &mut self,
        reason: ScreenShareCloseReason,
    ) -> Vec<ScreenShareEffect> {
        let source = self.active_source.take();
        let producer_id = self.producer_id.take();
        let was_active = self.state == ScreenShareState::Active;
        self.state = ScreenShareState::Idle;
        self.call_remains_active = true;

        let Some(src) = source else {
            return Vec::new();
        };
        let mut effects = vec![ScreenShareEffect::StopNativeCapture {
            source_id: src.source_id.clone(),
        }];
        if let Some(pid) = producer_id {
            effects.push(ScreenShareEffect::CloseSfuScreenProducer {
                room_id: self.room_id.clone(),
                producer_id: pid,
            });
        }
        if was_active {
            effects.push(ScreenShareEffect::BroadcastCallMediaState {
                call_id: self.call_id.clone(),
                screen_share_active: false,
            });
            effects.push(ScreenShareEffect::NotifyRoomShareEnded {
                call_id: self.call_id.clone(),
                room_id: self.room_id.clone(),
                source_id: src.source_id,
                reason,
                keep_call_active: true,
            });
        }
        effects
    }

    /// Stops local screen sharing cleanly at user request without dropping the call.
    pub fn stop_sharing(&mut self) -> Vec<ScreenShareEffect> {
        self.on_capture_source_closed(ScreenShareCloseReason::UserStopped)
    }
}

#[cfg(test)]
#[path = "screen_share_tests.rs"]
mod tests;
