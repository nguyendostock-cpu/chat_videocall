//! Phase 4 Opt-in Zero-PII Remote Client Telemetry, Geo-Media Region Selection,
//! and QUIC / Mars Smart Heartbeat Diagnostics FRB v2 APIs (`US-043`..`US-045`).
// FRB v2 requires owned parameters at the FFI boundary.
#![allow(clippy::needless_pass_by_value)]

use chrono::Utc;

use crate::telemetry::{
    TELEMETRY_SCHEMA_VERSION, TelemetryBatchRequest, TelemetryEvent, TelemetryTransportMode,
    sanitize_app_version, sanitize_region_hint,
};
use crate::transport::validate_region_code;

use super::dto_phase4::{
    MediaRegionOptionDto, MediaRegionStatusDto, TelemetryStatusDto, TransportDiagnosticsDto,
};
use super::error::{CoreError, CoreErrorCode};
use super::phase4_state::{DEFAULT_MEDIA_REGION, to_telemetry_platform};
use super::runtime::{CoreRuntime, get_runtime};

const META_TELEMETRY_OPT_IN: &str = "telemetry_opt_in";
const META_PREFERRED_MEDIA_REGION: &str = "preferred_media_region";

/// Enables or disables opt-in Zero-PII Remote Client Telemetry (default `false`, `US-043`).
pub async fn set_telemetry_opt_in(enabled: bool) -> Result<(), CoreError> {
    let rt = get_runtime()?;
    rt.phase4().telemetry().set_opt_in(enabled);
    let _ = rt
        .storage()
        .writer()
        .set_local_meta(META_TELEMETRY_OPT_IN, if enabled { "1" } else { "0" })
        .await;
    Ok(())
}

/// Returns current Remote Client Telemetry opt-in & queue status (`US-043`).
pub async fn get_telemetry_status() -> Result<TelemetryStatusDto, CoreError> {
    let rt = get_runtime()?;
    if let Ok(Some(saved)) = rt
        .storage()
        .reader()
        .get_local_meta(META_TELEMETRY_OPT_IN)
        .await
    {
        rt.phase4().telemetry().set_opt_in(saved.trim() == "1");
    }
    let status = rt.phase4().telemetry().status();
    Ok(TelemetryStatusDto {
        opt_in_enabled: status.opt_in_enabled,
        sample_rate_bps: status.sample_rate_bps,
        queued_events: status.queued_events,
        last_flushed_at_ms: status.last_flushed_at_ms,
    })
}

/// Generates a strictly Zero-PII JSON sample payload showing exactly what would be sent (`US-043`).
pub fn get_telemetry_sample_preview() -> Result<String, CoreError> {
    let rt = get_runtime()?;
    let now_ms = Utc::now().timestamp_millis().max(1);
    let status = rt.phase4().telemetry().status();
    let (heartbeat_secs, _) = rt.phase4().smart_heartbeat_status();

    let sample_batch = TelemetryBatchRequest {
        schema_version: TELEMETRY_SCHEMA_VERSION,
        sample_rate_bps: status.sample_rate_bps,
        platform: to_telemetry_platform(rt.config().platform),
        app_version: sanitize_app_version(&rt.config().app_version),
        region_hint: sanitize_region_hint(Some(&rt.phase4().active_region())),
        transport_mode: rt.phase4().active_transport(),
        events: vec![
            TelemetryEvent::sqlite_health(now_ms, 0, 65_536, Some(4)),
            TelemetryEvent::transport_fallback(
                now_ms,
                rt.phase4()
                    .quic_fallback_ms()
                    .and_then(|ms| u32::try_from(ms).ok()),
                Some(heartbeat_secs),
            ),
        ],
    };
    sample_batch.validate()?;
    serde_json::to_string_pretty(&sample_batch)
        .map_err(|_| CoreError::from_code(CoreErrorCode::Internal))
}

/// Flushes queued Zero-PII telemetry events to `POST /api/v1/telemetry/client-events` (`US-043`).
pub async fn flush_telemetry_now() -> Result<u32, CoreError> {
    let rt = get_runtime()?;
    let now_ms = Utc::now().timestamp_millis();
    let resp = rt
        .phase4()
        .telemetry()
        .flush_to_http(rt.http(), now_ms)
        .await?;
    Ok(resp.accepted_count)
}

/// Updates the preferred Geo-SFU / TURN media region (`None` or `"auto"` resets to auto, `US-044`).
pub async fn set_preferred_media_region(
    region: Option<String>,
) -> Result<MediaRegionStatusDto, CoreError> {
    let rt = get_runtime()?;
    let normalized = normalize_preferred_region(region)?;
    let available = fetch_or_default_regions(&rt).await;
    let (active_region, failover_applied) = select_active_region(normalized.as_deref(), &available);

    rt.phase4()
        .set_preferred_region(normalized.as_deref(), active_region.clone());
    rt.call_state().clear_ice_cache();
    let meta_val = normalized.as_deref().unwrap_or("auto");
    let _ = rt
        .storage()
        .writer()
        .set_local_meta(META_PREFERRED_MEDIA_REGION, meta_val)
        .await;

    let fallback_regions: Vec<String> = available
        .iter()
        .filter(|r| r.region_id != active_region && r.is_healthy)
        .map(|r| r.region_id.clone())
        .collect();

    Ok(MediaRegionStatusDto {
        preferred_region: normalized,
        active_region,
        failover_applied,
        fallback_regions,
        available_regions: available,
    })
}

/// Returns active QUIC/WSS transport mode, Mars Smart Heartbeat cadence, and Geo-Region diagnostics.
pub async fn get_transport_diagnostics() -> Result<TransportDiagnosticsDto, CoreError> {
    let rt = get_runtime()?;
    hydrate_preferred_region_meta(&rt).await;
    let available = fetch_or_default_regions(&rt).await;
    let active_mode = rt.phase4().active_transport();
    let (heartbeat_secs, is_relearning) = rt.phase4().smart_heartbeat_status();
    let preferred = rt
        .phase4()
        .preferred_region()
        .unwrap_or_else(|| "auto".to_owned());

    Ok(TransportDiagnosticsDto {
        active_transport: active_mode.as_str().to_owned(),
        is_udp_blocked: active_mode == TelemetryTransportMode::WssFallback,
        quic_fallback_ms: rt.phase4().quic_fallback_ms(),
        smart_heartbeat_secs: heartbeat_secs,
        is_relearning_heartbeat: is_relearning,
        active_media_region: rt.phase4().active_region(),
        preferred_media_region: preferred,
        available_regions: available,
    })
}

fn normalize_preferred_region(region: Option<String>) -> Result<Option<String>, CoreError> {
    let Some(raw) = region else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    let valid = validate_region_code(trimmed)?;
    Ok(Some(valid.to_owned()))
}

pub(super) async fn hydrate_preferred_region_meta(rt: &CoreRuntime) {
    if rt.phase4().preferred_region().is_some() {
        return;
    }
    if let Ok(Some(saved)) = rt
        .storage()
        .reader()
        .get_local_meta(META_PREFERRED_MEDIA_REGION)
        .await
    {
        let trimmed = saved.trim();
        if !trimmed.is_empty() && trimmed != "auto" && validate_region_code(trimmed).is_ok() {
            rt.phase4()
                .set_preferred_region(Some(trimmed), trimmed.to_owned());
        }
    }
}

async fn fetch_or_default_regions(rt: &CoreRuntime) -> Vec<MediaRegionOptionDto> {
    if rt.http().current_access_token().is_some()
        && let Ok(resp) = rt.http().list_media_regions().await
        && !resp.regions.is_empty()
    {
        return resp
            .regions
            .into_iter()
            .enumerate()
            .map(|(idx, r)| MediaRegionOptionDto {
                region_id: r.region_code,
                display_name: r.display_name,
                latency_ms: u32::try_from(25 + idx.saturating_mul(35)).unwrap_or(100),
                is_healthy: !r.health_status.eq_ignore_ascii_case("UNHEALTHY")
                    && !r.health_status.eq_ignore_ascii_case("DRAINING"),
            })
            .collect();
    }
    default_media_regions()
}

fn select_active_region(
    preferred: Option<&str>,
    available: &[MediaRegionOptionDto],
) -> (String, bool) {
    if let Some(pref) = preferred {
        if let Some(found) = available.iter().find(|r| r.region_id == pref) {
            if found.is_healthy {
                return (found.region_id.clone(), false);
            }
            if let Some(fallback) = available.iter().find(|r| r.is_healthy) {
                return (fallback.region_id.clone(), true);
            }
        }
        return (pref.to_owned(), false);
    }
    let best = available
        .iter()
        .find(|r| r.is_healthy)
        .map_or_else(|| DEFAULT_MEDIA_REGION.to_owned(), |r| r.region_id.clone());
    (best, false)
}

#[must_use]
fn default_media_regions() -> Vec<MediaRegionOptionDto> {
    vec![
        MediaRegionOptionDto {
            region_id: "ap-southeast".to_owned(),
            display_name: "Singapore (AP-Southeast)".to_owned(),
            latency_ms: 28,
            is_healthy: true,
        },
        MediaRegionOptionDto {
            region_id: "eu-west".to_owned(),
            display_name: "Frankfurt (EU-West)".to_owned(),
            latency_ms: 145,
            is_healthy: true,
        },
        MediaRegionOptionDto {
            region_id: "us-east".to_owned(),
            display_name: "Virginia (US-East)".to_owned(),
            latency_ms: 210,
            is_healthy: true,
        },
    ]
}
