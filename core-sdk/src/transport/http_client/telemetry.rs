//! Phase 4 Zero-PII Remote Client Telemetry REST ingestion endpoint (`US-043`, `api-design.md` §3.2 H).

use reqwest::Method;

use crate::telemetry::{TelemetryBatchRequest, TelemetryIngestResponse};
use crate::transport::TransportError;

use super::HttpClient;

/// Canonical Zero-PII client telemetry ingestion path (`api-design.md` §3.2 H).
pub const TELEMETRY_CLIENT_EVENTS_PATH: &str = "/api/v1/telemetry/client-events";

impl HttpClient {
    /// `POST /api/v1/telemetry/client-events` — uploads a validated, Zero-PII batch of up to `50`
    /// quantitative client telemetry events (`202 Accepted`).
    pub async fn submit_telemetry_batch(
        &self,
        batch: &TelemetryBatchRequest,
    ) -> Result<TelemetryIngestResponse, TransportError> {
        batch.validate()?;
        self.send_json_authed(
            Method::POST,
            TELEMETRY_CLIENT_EVENTS_PATH,
            Some(batch),
            None,
        )
        .await
    }
}
