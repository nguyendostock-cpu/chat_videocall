//! Pure Functional Core validators and normalizers for Zero-PII client telemetry (`US-043`, `WP-37`).

use chrono::{DateTime, Duration, Utc};

use chat_common::error::AppError;

use super::types::{
    MAX_REPORTED_HEARTBEAT_SECS, MAX_SAMPLE_RATE_BPS, MAX_TELEMETRY_BATCH_EVENTS,
    MIN_REPORTED_HEARTBEAT_SECS, MIN_SAMPLE_RATE_BPS, NormalizedTelemetryRow,
    TELEMETRY_SCHEMA_VERSION, TelemetryBatchRequest, TelemetryEventDto, TelemetryEventKind,
    TelemetryTransportMode,
};

const MAX_APP_VERSION_LEN: usize = 32;
const MAX_DURATION_METRIC_MS: u32 = 600_000;
const MAX_QUIC_FALLBACK_METRIC_MS: u32 = 60_000;
const MAX_PAST_SKEW_DAYS: i64 = 7;
const MAX_FUTURE_SKEW_SECS: i64 = 300;

/// Parses and validates a raw JSON payload against [`TelemetryBatchRequest`].
///
/// Rejects unknown/PII fields with `400 INVALID_INPUT` (`#[serde(deny_unknown_fields)]`).
pub fn parse_and_validate_batch(
    raw_body: &[u8],
    now: DateTime<Utc>,
) -> Result<(Vec<NormalizedTelemetryRow>, u64), AppError> {
    let batch: TelemetryBatchRequest =
        serde_json::from_slice(raw_body).map_err(|_| AppError::InvalidInput {
            message: "Invalid telemetry batch payload or disallowed field".to_owned(),
        })?;
    validate_and_normalize_batch(&batch, now)
}

/// Validates batch metadata and every quantitative event, returning Zero-PII rows plus
/// the count of QUIC-to-WSS fallback occurrences to record in Prometheus.
pub fn validate_and_normalize_batch(
    batch: &TelemetryBatchRequest,
    now: DateTime<Utc>,
) -> Result<(Vec<NormalizedTelemetryRow>, u64), AppError> {
    if batch.schema_version != TELEMETRY_SCHEMA_VERSION {
        return Err(invalid("Unsupported telemetry schema_version"));
    }
    if !(MIN_SAMPLE_RATE_BPS..=MAX_SAMPLE_RATE_BPS).contains(&batch.sample_rate_bps) {
        return Err(invalid("sample_rate_bps must be within 1..=10000"));
    }
    if batch.events.is_empty() || batch.events.len() > MAX_TELEMETRY_BATCH_EVENTS {
        return Err(invalid("Telemetry batch must contain 1..=50 events"));
    }
    validate_app_version(&batch.app_version)?;
    validate_region_hint(&batch.region_hint)?;

    let sample_rate_bps = i32::try_from(batch.sample_rate_bps)
        .map_err(|_| invalid("sample_rate_bps out of range"))?;
    let mut rows = Vec::with_capacity(batch.events.len());
    let mut fallback_hits: u64 = 0;

    for event in &batch.events {
        let row = normalize_event(batch, event, sample_rate_bps, now)?;
        if batch.transport_mode == TelemetryTransportMode::WssFallback
            || event.event_kind == TelemetryEventKind::TransportFallback
        {
            fallback_hits = fallback_hits.saturating_add(1);
        }
        rows.push(row);
    }

    Ok((rows, fallback_hits))
}

fn normalize_event(
    batch: &TelemetryBatchRequest,
    event: &TelemetryEventDto,
    sample_rate_bps: i32,
    now: DateTime<Utc>,
) -> Result<NormalizedTelemetryRow, AppError> {
    if event.recorded_at_ms <= 0 {
        return Err(invalid("recorded_at_ms must be positive"));
    }
    let raw_ts = DateTime::<Utc>::from_timestamp_millis(event.recorded_at_ms)
        .ok_or_else(|| invalid("recorded_at_ms is not a valid timestamp"))?;
    let earliest = now - Duration::days(MAX_PAST_SKEW_DAYS);
    let latest = now + Duration::seconds(MAX_FUTURE_SKEW_SECS);
    // Clamp client clock skew into active monthly partitions while preserving ordering.
    let recorded_at = raw_ts.clamp(earliest, latest);

    let cold_start_ms =
        check_opt_u32(event.cold_start_ms, MAX_DURATION_METRIC_MS, "cold_start_ms")?;
    let sqlite_busy_count =
        check_opt_u32(event.sqlite_busy_count, u32::MAX / 2, "sqlite_busy_count")?;
    let fts_p95_ms = check_opt_u32(event.fts_p95_ms, MAX_DURATION_METRIC_MS, "fts_p95_ms")?;
    let quic_fallback_ms = check_opt_u32(
        event.quic_fallback_ms,
        MAX_QUIC_FALLBACK_METRIC_MS,
        "quic_fallback_ms",
    )?;
    let smart_heartbeat_secs = check_opt_heartbeat(event.smart_heartbeat_secs)?;
    let wal_size_bytes = match event.wal_size_bytes {
        Some(v) => Some(i64::try_from(v).map_err(|_| invalid("wal_size_bytes exceeds i64"))?),
        None => None,
    };

    Ok(NormalizedTelemetryRow {
        recorded_at,
        event_kind: event.event_kind,
        platform: batch.platform,
        app_version: batch.app_version.clone(),
        region_hint: batch.region_hint.clone(),
        transport_mode: batch.transport_mode,
        sample_rate_bps,
        crash_free: event.crash_free,
        cold_start_ms,
        sqlite_busy_count,
        wal_size_bytes,
        fts_p95_ms,
        quic_fallback_ms,
        smart_heartbeat_secs,
    })
}

fn check_opt_u32(value: Option<u32>, max: u32, label: &str) -> Result<Option<i32>, AppError> {
    let Some(v) = value else {
        return Ok(None);
    };
    if v > max {
        return Err(AppError::InvalidInput {
            message: format!("{label} exceeds upper bound"),
        });
    }
    let as_i32 = i32::try_from(v).map_err(|_| invalid("metric value overflows i32"))?;
    Ok(Some(as_i32))
}

fn check_opt_heartbeat(value: Option<u32>) -> Result<Option<i32>, AppError> {
    let Some(secs) = value else {
        return Ok(None);
    };
    if !(MIN_REPORTED_HEARTBEAT_SECS..=MAX_REPORTED_HEARTBEAT_SECS).contains(&secs) {
        return Err(invalid("smart_heartbeat_secs must be within 15..=600"));
    }
    Ok(Some(i32::try_from(secs).unwrap_or(600)))
}

fn validate_app_version(raw: &str) -> Result<(), AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_APP_VERSION_LEN || trimmed != raw {
        return Err(invalid("app_version must be 1..=32 ASCII characters"));
    }
    let ok = trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'));
    if !ok {
        return Err(invalid("app_version contains disallowed characters"));
    }
    Ok(())
}

fn validate_region_hint(raw: &str) -> Result<(), AppError> {
    if raw == "auto" {
        return Ok(());
    }
    let ok = raw
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !(2..=32).contains(&raw.len()) || !ok {
        return Err(invalid("region_hint must be 'auto' or ^[a-z0-9-]{2,32}$"));
    }
    Ok(())
}

fn invalid(msg: &str) -> AppError {
    AppError::InvalidInput {
        message: msg.to_owned(),
    }
}
