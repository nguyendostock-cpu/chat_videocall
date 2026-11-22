//! Safe, zero-`unsafe` local filesystem disk utilization probe with 15s TTL caching (`HRK-G3-03`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chat_common::error::AppError;

use super::DiskUsageProbe;

/// Default TTL for cached disk usage percentage measurements (avoids per-request subprocess calls).
pub const DEFAULT_DISK_PROBE_CACHE_TTL: Duration = Duration::from_secs(15);

/// Measures disk utilization percentage (`0.0..=100.0`) for the volume containing `target_path`.
///
/// Uses `df -Pk <path>` on Unix and `fsutil volume diskfree <drive_root>` on Windows with zero
/// `unsafe` code, caching readings for `cache_ttl` (default `15s`).
#[derive(Debug)]
pub struct LocalPathDiskUsageProbe {
    target_path: PathBuf,
    cache_ttl: Duration,
    cached: Mutex<Option<(Instant, f64)>>,
}

impl LocalPathDiskUsageProbe {
    /// Creates a disk probe targeting `target_path` with the default `15s` cache TTL.
    #[must_use]
    pub fn new(target_path: impl Into<PathBuf>) -> Self {
        Self::with_cache_ttl(target_path, DEFAULT_DISK_PROBE_CACHE_TTL)
    }

    /// Creates a disk probe with a custom cache TTL (useful for unit tests).
    #[must_use]
    pub fn with_cache_ttl(target_path: impl Into<PathBuf>, cache_ttl: Duration) -> Self {
        Self {
            target_path: target_path.into(),
            cache_ttl,
            cached: Mutex::new(None),
        }
    }

    fn lock_cache(&self) -> std::sync::MutexGuard<'_, Option<(Instant, f64)>> {
        match self.cached.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

impl DiskUsageProbe for LocalPathDiskUsageProbe {
    fn media_disk_usage_pct(&self) -> Result<f64, AppError> {
        let now = Instant::now();
        {
            let guard = self.lock_cache();
            if let Some((captured_at, pct)) = *guard
                && now.saturating_duration_since(captured_at) < self.cache_ttl
            {
                return Ok(pct);
            }
        }

        let probe_dir = resolve_existing_ancestor(&self.target_path);
        let measured = measure_disk_usage_pct(&probe_dir)?;

        let mut guard = self.lock_cache();
        *guard = Some((Instant::now(), measured));
        Ok(measured)
    }
}

/// Walks ancestors of `path` to find the nearest existing directory (fallback: current dir).
pub(crate) fn resolve_existing_ancestor(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        if !ancestor.as_os_str().is_empty() && ancestor.exists() {
            return ancestor.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Parses POSIX `df -Pk <path>` output into a clamped disk usage percentage (`0.0..=100.0`).
#[cfg_attr(not(unix), allow(dead_code))]
#[allow(clippy::cast_precision_loss)]
pub(crate) fn parse_df_pk_output(stdout: &str) -> Result<f64, AppError> {
    let data_line = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .nth(1)
        .ok_or_else(|| disk_probe_error("df -Pk returned insufficient output lines"))?;

    let cols: Vec<&str> = data_line.split_whitespace().collect();
    if let (Some(total_s), Some(used_s)) = (cols.get(1), cols.get(2))
        && let (Ok(total), Ok(used)) = (total_s.parse::<u64>(), used_s.parse::<u64>())
        && total > 0
    {
        return Ok(((used as f64) * 100.0 / (total as f64)).clamp(0.0, 100.0));
    }

    if let Some(cap_token) = cols.get(4)
        && let Some(stripped) = cap_token.strip_suffix('%')
        && let Ok(pct) = stripped.parse::<f64>()
    {
        return Ok(pct.clamp(0.0, 100.0));
    }

    Err(disk_probe_error("failed to parse df -Pk utilization line"))
}

/// Parses Windows `fsutil volume diskfree <drive_root>` output into disk usage `%` (`0.0..=100.0`).
///
/// Line 1 carries free bytes and line 2 carries total bytes prior to the `(` human-readable suffix.
#[cfg_attr(not(windows), allow(dead_code))]
#[allow(clippy::cast_precision_loss)]
pub(crate) fn parse_fsutil_diskfree_output(stdout: &str) -> Result<f64, AppError> {
    let mut lines = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let free_line = lines
        .next()
        .ok_or_else(|| disk_probe_error("fsutil output missing free bytes line"))?;
    let total_line = lines
        .next()
        .ok_or_else(|| disk_probe_error("fsutil output missing total bytes line"))?;

    let free_bytes = parse_fsutil_byte_line(free_line)?;
    let total_bytes = parse_fsutil_byte_line(total_line)?;
    if total_bytes == 0 {
        return Err(disk_probe_error("fsutil reported zero total volume bytes"));
    }

    let used_bytes = total_bytes.saturating_sub(free_bytes);
    Ok(((used_bytes as f64) * 100.0 / (total_bytes as f64)).clamp(0.0, 100.0))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn parse_fsutil_byte_line(line: &str) -> Result<u64, AppError> {
    let after_colon = line.split_once(':').map_or(line, |(_, rhs)| rhs);
    let before_paren = after_colon
        .split_once('(')
        .map_or(after_colon, |(lhs, _)| lhs);
    let digits: String = before_paren.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return Err(disk_probe_error("fsutil byte count contained no digits"));
    }
    digits
        .parse::<u64>()
        .map_err(|_| disk_probe_error("fsutil byte count overflowed u64"))
}

#[cfg(unix)]
fn measure_disk_usage_pct(existing_dir: &Path) -> Result<f64, AppError> {
    let output = Command::new("df")
        .arg("-Pk")
        .arg(existing_dir)
        .output()
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    if !output.status.success() {
        return Err(disk_probe_error("df -Pk exited with non-zero status"));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_df_pk_output(&stdout)
}

#[cfg(windows)]
fn measure_disk_usage_pct(existing_dir: &Path) -> Result<f64, AppError> {
    let drive_root = resolve_windows_volume_root(existing_dir);
    let output = Command::new("fsutil")
        .args(["volume", "diskfree", &drive_root])
        .output()
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    if !output.status.success() {
        return Err(disk_probe_error(
            "fsutil volume diskfree exited with non-zero status",
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_fsutil_diskfree_output(&stdout)
}

#[cfg(not(any(unix, windows)))]
fn measure_disk_usage_pct(_existing_dir: &Path) -> Result<f64, AppError> {
    Err(disk_probe_error(
        "local disk usage probe unsupported on target OS",
    ))
}

#[cfg(windows)]
fn resolve_windows_volume_root(path: &Path) -> String {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = abs.to_string_lossy();
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let mut chars = trimmed.chars();
    if let (Some(drive), Some(':')) = (chars.next(), chars.next())
        && drive.is_ascii_alphabetic()
    {
        return format!("{drive}:\\");
    }
    trimmed.to_owned()
}

fn disk_probe_error(message: &str) -> AppError {
    AppError::Storage(Box::new(std::io::Error::other(message)))
}

#[cfg(test)]
#[path = "disk_probe_tests.rs"]
mod tests;
