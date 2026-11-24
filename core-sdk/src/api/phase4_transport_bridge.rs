//! Transport connector bridge (`QUIC` + `<= 2s` `WSS` fallback, Mars `SmartHeartbeatTracker`)
//! and non-blocking Zero-PII telemetry recording + auto-flush (`HRK-G3-P4-01`, `MED-G3-P4-02`).

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use chat_proto::v1 as proto;
use chrono::Utc;
use reqwest::Url;
use tracing::debug;

use crate::secrets::SecretString;
use crate::telemetry::{TelemetryEvent, TelemetryTransportMode};
use crate::transport::{
    QuicClientConfig, SmartHeartbeatTracker, TransportConnectDiagnostics, TransportMode,
};

use super::dto::NetworkStatus;
use super::runtime::CoreRuntime;

/// Builds a `QuicClientConfig` when `ws_url` uses `wss://` or `quic://`; returns `None` for
/// plaintext `ws://` endpoints so local dev/test loops stay strictly `WSS_ONLY` (`HRK-G3-P4-01`).
pub(super) async fn build_quic_config_for_ws_url(
    ws_url: &str,
    access_token: SecretString,
    device_id: String,
    platform: proto::Platform,
    app_version: String,
    smart_heartbeat: Arc<SmartHeartbeatTracker>,
) -> Option<QuicClientConfig> {
    let parsed = Url::parse(ws_url).ok()?;
    let scheme = parsed.scheme();
    if !scheme.eq_ignore_ascii_case("wss") && !scheme.eq_ignore_ascii_case("quic") {
        return None;
    }
    let host = parsed.host_str()?.trim();
    if host.is_empty() {
        return None;
    }
    let port = parsed.port().unwrap_or(443);
    let server_addr = resolve_quic_socket_addr(host, port).await?;
    let profile_key = smart_heartbeat.active_snapshot().profile_key;

    let mut cfg = QuicClientConfig::new(
        server_addr,
        host.to_owned(),
        access_token,
        device_id,
        platform,
        app_version,
    );
    cfg.smart_heartbeat_tracker = Some(smart_heartbeat);
    cfg.network_profile_key = profile_key;
    Some(cfg)
}

async fn resolve_quic_socket_addr(host: &str, port: u16) -> Option<SocketAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, port));
    }
    let mut addrs = tokio::net::lookup_host((host, port)).await.ok()?;
    addrs.next()
}

/// Applies real [`TransportConnectDiagnostics`] to [`super::phase4_state::Phase4RuntimeState`]
/// and emits a Zero-PII `TransportFallback` telemetry event when QUIC fell back to WSS.
pub(super) fn record_transport_outcome(
    rt: &CoreRuntime,
    diagnostics: &TransportConnectDiagnostics,
) {
    let mode = diagnostics.mode.to_telemetry_mode();
    rt.phase4()
        .set_transport_diagnostics(mode, diagnostics.quic_fallback_ms);

    if diagnostics.mode == TransportMode::WssFallback {
        let now_ms = Utc::now().timestamp_millis().max(1);
        let fallback_u32 = diagnostics
            .quic_fallback_ms
            .and_then(|ms| u32::try_from(ms.min(60_000)).ok());
        let (hb_secs, _) = rt.phase4().smart_heartbeat_status();
        let clamped_hb = hb_secs.clamp(15, 600);
        record_and_auto_flush_telemetry(
            rt,
            TelemetryEvent::transport_fallback(now_ms, fallback_u32, Some(clamped_hb)),
        );
    }
}

/// Records a Zero-PII `SqliteHealth` telemetry event (e.g. after idle maintenance or DB verify).
pub(super) fn record_sqlite_health_telemetry(
    rt: &CoreRuntime,
    busy_count: u32,
    wal_size_bytes: u64,
    fts_p95_ms: Option<u32>,
) {
    let now_ms = Utc::now().timestamp_millis().max(1);
    let event = TelemetryEvent::sqlite_health(now_ms, busy_count, wal_size_bytes, fts_p95_ms);
    record_and_auto_flush_telemetry(rt, event);
}

/// Records an event into [`crate::telemetry::TelemetryCollector`] and spawns a non-blocking HTTP
/// flush when `opt_in == true`, the device is online, and an access token is active (`MED-G3-P4-02`).
pub(super) fn record_and_auto_flush_telemetry(rt: &CoreRuntime, event: TelemetryEvent) {
    let enqueued = rt.phase4().telemetry().record(event);
    if !enqueued {
        return;
    }
    if rt.network_status() != NetworkStatus::Online || rt.http().current_access_token().is_none() {
        return;
    }
    let status = rt.phase4().telemetry().status();
    if !status.opt_in_enabled || status.queued_events == 0 {
        return;
    }

    let phase4 = rt.phase4_arc();
    let http = rt.http().clone();
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(async move {
            let now_ms = Utc::now().timestamp_millis();
            if let Err(err) = phase4.telemetry().flush_to_http(&http, now_ms).await {
                debug!(
                    target: "core_sdk::api::phase4_transport_bridge",
                    error_code = err.code().as_str(),
                    "background telemetry auto-flush deferred"
                );
            }
        });
    }
}

/// Pure mapper used in unit tests to verify default transport mode is never faked as `QUIC`.
#[must_use]
pub(super) const fn initial_transport_mode() -> TelemetryTransportMode {
    TelemetryTransportMode::WssOnly
}
