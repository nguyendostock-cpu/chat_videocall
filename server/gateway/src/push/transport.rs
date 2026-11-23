//! HTTP/2 push transport boundary (`PushHttpTransport`) and `reqwest` production adapter (`WP-15`).

use std::fmt;

use async_trait::async_trait;

use chat_common::error::AppError;

use crate::circuit_breaker::ExternalCircuitBreakers;

use super::types::{PushProvider, PushTransportRequest};

/// HTTP transport boundary for `APNs` / `FCM` calls (mockable in unit tests without network).
#[async_trait]
pub trait PushHttpTransport: Send + Sync + fmt::Debug {
    /// Sends one prepared Zero-PII push request over HTTP/2.
    async fn send(&self, request: &PushTransportRequest) -> Result<(), AppError>;
}

/// Production `reqwest` HTTP/2 transport configured strictly from [`ExternalCircuitBreakers`]
/// (`connect_timeout <= 5s`, `read_timeout <= 10s`).
pub struct ReqwestPushTransport {
    apns_client: reqwest::Client,
    fcm_client: reqwest::Client,
}

impl fmt::Debug for ReqwestPushTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReqwestPushTransport")
            .finish_non_exhaustive()
    }
}

impl ReqwestPushTransport {
    /// Builds dedicated APNs and FCM HTTP clients inheriting explicit circuit-breaker timeouts.
    pub fn from_breakers(breakers: &ExternalCircuitBreakers) -> Result<Self, AppError> {
        let apns_client = breakers.push_apns.config().build_http_client()?;
        let fcm_client = breakers.push_fcm.config().build_http_client()?;
        Ok(Self {
            apns_client,
            fcm_client,
        })
    }
}

#[async_trait]
impl PushHttpTransport for ReqwestPushTransport {
    async fn send(&self, request: &PushTransportRequest) -> Result<(), AppError> {
        let (client, service) = match request.provider {
            PushProvider::ApnsVoip | PushProvider::ApnsAlert => (&self.apns_client, "push_apns"),
            PushProvider::FcmData => (&self.fcm_client, "push_fcm"),
        };

        let mut builder = client.post(request.url.expose()).json(&request.body_json);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        if let Some(bearer) = request.auth_bearer.as_ref() {
            builder = builder.bearer_auth(bearer.expose());
        }

        let response = builder
            .send()
            .await
            .map_err(|_| AppError::ExternalUnavailable { service })?;
        if !response.status().is_success() {
            return Err(AppError::ExternalUnavailable { service });
        }
        Ok(())
    }
}
