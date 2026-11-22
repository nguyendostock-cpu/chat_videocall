//! Core lifecycle, platform, and maintenance DTOs for FRB v2 (`api-design.md` §4.2).

use std::fmt;

pub(crate) use super::dto_events::CoreEvent;

/// Supported 5-OS client platforms (`api-design.md` §2.2 & §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClientPlatform {
    Windows,
    Macos,
    Linux,
    Android,
    Ios,
}

impl ClientPlatform {
    /// Returns the canonical wire string used in REST auth payloads.
    #[must_use]
    pub(crate) const fn as_wire_str(self) -> &'static str {
        match self {
            Self::Windows => "WINDOWS",
            Self::Macos => "MACOS",
            Self::Linux => "LINUX",
            Self::Android => "ANDROID",
            Self::Ios => "IOS",
        }
    }

    /// Parses a wire platform string (case-insensitive) into [`ClientPlatform`].
    #[must_use]
    pub(crate) fn from_wire_str(raw: &str) -> Self {
        match raw.to_ascii_uppercase().as_str() {
            "MACOS" => Self::Macos,
            "LINUX" => Self::Linux,
            "ANDROID" => Self::Android,
            "IOS" => Self::Ios,
            _ => Self::Windows,
        }
    }

    /// Returns `true` for mobile operating systems (`Android`, `iOS`).
    #[must_use]
    pub(crate) const fn is_mobile(self) -> bool {
        matches!(self, Self::Android | Self::Ios)
    }
}

/// Application OS lifecycle phase forwarded from Flutter (`WidgetsBindingObserver`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppLifecyclePhase {
    Foreground,
    Background,
    Detached,
}

/// Host network reachability state forwarded from Flutter (`connectivity_plus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkStatus {
    Online,
    Offline,
}

/// WebSocket connection state pushed to Flutter UI (`api-design.md` §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionStateDto {
    Connecting,
    Connected,
    Offline,
    Draining,
}

/// Deterministic timeline marker category inserted into local `SQLite` history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimelineMarkerKindDto {
    SyncGapExpired,
    EpochReset,
}

/// Disk-streaming media transfer state pushed to Flutter UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaTransferStateDto {
    InProgress,
    Completed,
    Failed,
}

/// Initialization configuration passed from Flutter to [`super::system::init_core_sdk`].
#[derive(Clone, PartialEq, Eq)]
pub struct CoreInitConfig {
    pub db_dir_path: String,
    pub media_cache_dir_path: String,
    pub server_base_url: String,
    pub ws_url: String,
    pub platform: ClientPlatform,
    pub app_version: String,
    pub device_name: String,
    pub mobile_db_key_hex: Option<String>,
}

impl fmt::Debug for CoreInitConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoreInitConfig")
            .field("db_dir_path", &self.db_dir_path)
            .field("media_cache_dir_path", &self.media_cache_dir_path)
            .field("server_base_url", &self.server_base_url)
            .field("ws_url", &self.ws_url)
            .field("platform", &self.platform)
            .field("app_version", &self.app_version)
            .field("device_name", &self.device_name)
            .field(
                "mobile_db_key_hex",
                &self.mobile_db_key_hex.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Result summary returned by [`super::system::run_idle_maintenance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaintenanceReportDto {
    pub reclaimed_bytes: u64,
    pub wal_checkpointed: bool,
}
