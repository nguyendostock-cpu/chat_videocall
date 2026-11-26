//! Zero-`unsafe` host OS disk free space probe with `15s` TTL cache and honest probe-source
//! tracking (`"HOST_NATIVE"` / `"OS_COMMAND"` / `"FALLBACK"`) — 100% read-only (`STO-01`, `STO-04`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::Utc;
use tracing::debug;

use crate::storage::normalize_verbatim_path;
use crate::telemetry::TelemetryEvent;

use super::phase4_transport_bridge::record_and_auto_flush_telemetry;
use super::runtime::CoreRuntime;

const DISK_PROBE_CACHE_TTL: Duration = Duration::from_secs(15);

/// Probe source when free bytes were supplied by native 5-OS host channel (`StatFs` / `URL` / `GetDiskFreeSpaceExW` / `statvfs`).
pub(super) const PROBE_SOURCE_HOST_NATIVE: &str = "HOST_NATIVE";
/// Probe source when free bytes were measured via OS CLI (`fsutil` / `df -Pk`).
pub(super) const PROBE_SOURCE_OS_COMMAND: &str = "OS_COMMAND";
/// Probe source when neither host channel nor OS probe was available.
pub(super) const PROBE_SOURCE_FALLBACK: &str = "FALLBACK";

#[derive(Debug, Clone)]
struct CachedProbeEntry {
    target_path: PathBuf,
    probed_at: Instant,
    available_bytes: u64,
    source: &'static str,
}

/// Thread-safe, zero-`unsafe` OS disk space probe caching results for `15s` with probe-source attribution.
#[derive(Debug, Default)]
pub(super) struct DiskSpaceProbe {
    cached: Mutex<Option<CachedProbeEntry>>,
}

impl DiskSpaceProbe {
    #[must_use]
    pub(super) const fn new() -> Self {
        Self {
            cached: Mutex::new(None),
        }
    }

    /// Seeds the probe cache with an explicit probe source (`HOST_NATIVE` / `OS_COMMAND` / `FALLBACK`).
    pub(super) fn seed_cached_with_source(
        &self,
        target_path: PathBuf,
        available_bytes: u64,
        source: &'static str,
    ) {
        if let Ok(mut guard) = self.cached.lock() {
            *guard = Some(CachedProbeEntry {
                target_path,
                probed_at: Instant::now(),
                available_bytes,
                source,
            });
        }
    }

    /// Returns cached available bytes if fresh (`<= 15s`), otherwise probes the OS filesystem.
    #[cfg(test)]
    pub(super) fn probe_available_bytes(&self, path: &Path, fallback_bytes: u64) -> u64 {
        self.probe_available_bytes_with_source(path, fallback_bytes)
            .0
    }

    /// Returns `(available_bytes, probe_source)` from the fresh `15s` cache or an OS probe.
    pub(super) fn probe_available_bytes_with_source(
        &self,
        path: &Path,
        fallback_bytes: u64,
    ) -> (u64, &'static str) {
        let normalized = resolve_existing_probe_target(path);
        if let Ok(guard) = self.cached.lock()
            && let Some(entry) = guard.as_ref()
            && entry.target_path == normalized
            && entry.probed_at.elapsed() < DISK_PROBE_CACHE_TTL
        {
            return (entry.available_bytes, entry.source);
        }
        let (measured, source) = match probe_os_available_bytes(&normalized) {
            Some(bytes) => (bytes, PROBE_SOURCE_OS_COMMAND),
            None => (fallback_bytes, PROBE_SOURCE_FALLBACK),
        };
        self.seed_cached_with_source(normalized, measured, source);
        (measured, source)
    }
}

/// 100% read-only disk free space probe for `rt`'s media cache directory (zero silent auto-eviction).
pub(super) async fn probe_disk_space_readonly(rt: &CoreRuntime) -> (u64, &'static str) {
    let probe_path = PathBuf::from(&rt.config().media_cache_dir_path);
    let fallback = rt.phase4().available_bytes();
    let phase4 = rt.phase4_arc();
    let (available_bytes, source) = tokio::task::spawn_blocking(move || {
        phase4
            .disk_probe()
            .probe_available_bytes_with_source(&probe_path, fallback)
    })
    .await
    .unwrap_or((fallback, PROBE_SOURCE_FALLBACK));

    rt.phase4()
        .set_storage_pressure_stats(available_bytes, rt.phase4().last_freed_bytes());
    (available_bytes, source)
}

/// Seeds the disk probe cache for `rt`'s media cache directory using `"HOST_NATIVE"`.
pub(super) fn seed_host_disk_probe(rt: &CoreRuntime, available_bytes: u64) {
    let target = resolve_existing_probe_target(Path::new(&rt.config().media_cache_dir_path));
    rt.phase4().disk_probe().seed_cached_with_source(
        target,
        available_bytes,
        PROBE_SOURCE_HOST_NATIVE,
    );
}

/// Records a Zero-PII `StorageEviction` telemetry event and triggers non-blocking flush.
pub(super) fn record_low_storage_eviction_telemetry(rt: &CoreRuntime) {
    let now_ms = Utc::now().timestamp_millis().max(1);
    let event = TelemetryEvent::storage_eviction(now_ms);
    record_and_auto_flush_telemetry(rt, event);
}

pub(super) fn resolve_existing_probe_target(path: &Path) -> PathBuf {
    let mut cur = path.to_path_buf();
    while !cur.exists() {
        if !cur.pop() {
            return std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        }
    }
    let resolved = std::fs::canonicalize(&cur).unwrap_or(cur);
    normalize_verbatim_path(&resolved)
}

#[cfg(windows)]
fn probe_os_available_bytes(target: &Path) -> Option<u64> {
    let output = Command::new("fsutil")
        .arg("volume")
        .arg("diskfree")
        .arg(target)
        .output()
        .ok()?;
    if !output.status.success() {
        debug!(
            target: "core_sdk::api::phase4_disk_probe",
            status = ?output.status.code(),
            "fsutil volume diskfree returned non-zero status"
        );
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_windows_fsutil_avail_bytes(&stdout)
}

#[cfg(not(windows))]
fn probe_os_available_bytes(target: &Path) -> Option<u64> {
    let output = Command::new("df").arg("-Pk").arg(target).output().ok()?;
    if !output.status.success() {
        debug!(
            target: "core_sdk::api::phase4_disk_probe",
            status = ?output.status.code(),
            "df -Pk returned non-zero status"
        );
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_unix_df_avail_bytes(&stdout)
}

/// Pure parser for Windows `fsutil volume diskfree <path>` output (locale-resilient).
#[cfg(any(windows, test))]
#[must_use]
pub(super) fn parse_windows_fsutil_avail_bytes(stdout: &str) -> Option<u64> {
    let mut colon_values: Vec<(&str, u64)> = Vec::new();
    for line in stdout.lines() {
        let Some((label, rhs)) = line.split_once(':') else {
            continue;
        };
        let before_paren = rhs.split('(').next().unwrap_or(rhs);
        let digits: String = before_paren.chars().filter(char::is_ascii_digit).collect();
        if let Ok(val) = digits.parse::<u64>() {
            colon_values.push((label.trim(), val));
        }
    }
    if let Some((_, val)) = colon_values.iter().find(|(lbl, _)| {
        let lower = lbl.to_ascii_lowercase();
        lower.contains("quota free") || lower.contains("avail free")
    }) {
        return Some(*val);
    }
    colon_values
        .get(2)
        .or_else(|| colon_values.first())
        .map(|(_, val)| *val)
}

/// Pure parser for POSIX `df -Pk <path>` output (`Available` column in `1024`-byte blocks).
#[cfg(any(not(windows), test))]
#[must_use]
pub(super) fn parse_unix_df_avail_bytes(stdout: &str) -> Option<u64> {
    for line in stdout.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if let Some(raw_avail) = cols.get(3)
            && let Ok(avail_kib) = raw_avail.parse::<u64>()
        {
            return Some(avail_kib.saturating_mul(1024));
        }
    }
    None
}
