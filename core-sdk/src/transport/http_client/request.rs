//! Low-level HTTP/2 request execution, single-flight token auto-refresh, and error parsing.

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tracing::debug;
use url::Url;

use crate::secrets::{KEY_REFRESH_TOKEN, SecretString};
use crate::transport::{CoreErrorCode, TransportError};

use super::HttpClient;
use super::auth::{RefreshTokenRequest, RefreshTokenResponse};

/// Unified JSON error payload returned by backend REST endpoints (`api-design.md` §3.1).
#[derive(Debug, Clone, Deserialize)]
struct ApiErrorEnvelope {
    #[serde(default)]
    error_code: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    retry_after_secs: Option<u64>,
}

impl HttpClient {
    pub(super) async fn send_json_public<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<T, TransportError> {
        let url = self.build_url(path)?;
        let resp = self
            .execute_once(method, url, body, None, idempotency_key)
            .await?;
        parse_json_response(resp).await
    }

    pub(super) async fn send_empty_public<B: Serialize + Sync>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<(), TransportError> {
        let url = self.build_url(path)?;
        let resp = self.execute_once(method, url, body, None, None).await?;
        parse_empty_response(resp).await
    }

    pub(super) async fn send_json_authed<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<T, TransportError> {
        let url = self.build_url(path)?;
        self.send_json_authed_url(method, url, body, idempotency_key)
            .await
    }

    pub(super) async fn send_json_authed_url<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<T, TransportError> {
        let resp = self
            .execute_authed_with_single_refresh(method, url, body, idempotency_key)
            .await?;
        parse_json_response(resp).await
    }

    pub(super) async fn send_empty_authed<B: Serialize + Sync>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<(), TransportError> {
        let url = self.build_url(path)?;
        self.send_empty_authed_url(method, url, body, idempotency_key)
            .await
    }

    pub(super) async fn send_empty_authed_url<B: Serialize + Sync>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<(), TransportError> {
        let resp = self
            .execute_authed_with_single_refresh(method, url, body, idempotency_key)
            .await?;
        parse_empty_response(resp).await
    }

    pub(super) async fn refresh_tokens_locked(
        &self,
    ) -> Result<RefreshTokenResponse, TransportError> {
        let refresh_token = self
            .secret_store
            .get_secret(KEY_REFRESH_TOKEN)?
            .ok_or_else(|| {
                TransportError::new(
                    CoreErrorCode::Unauthenticated,
                    "no refresh token available in secret store",
                )
                .with_retryable(false)
            })?;
        let device_id = self.current_device_id().ok_or_else(|| {
            TransportError::new(
                CoreErrorCode::Unauthenticated,
                "device_id missing for refresh request",
            )
            .with_retryable(false)
        })?;

        let req = RefreshTokenRequest {
            refresh_token: refresh_token.expose().to_owned(),
            device_id,
        };
        let url = self.build_url("/api/v1/auth/refresh")?;
        let resp = self
            .execute_once(Method::POST, url, Some(&req), None, None)
            .await?;
        if !resp.status().is_success() {
            let err = parse_error_response(resp).await;
            if is_terminal_session_error(err.code()) {
                self.clear_local_session();
            }
            return Err(err);
        }

        let refreshed: RefreshTokenResponse = parse_json_response(resp).await?;
        self.secret_store.set_secret(
            KEY_REFRESH_TOKEN,
            &SecretString::new(refreshed.refresh_token.clone()),
        )?;
        self.set_access_token_with_ttl(
            SecretString::new(refreshed.access_token.clone()),
            refreshed.access_expires_in_secs,
        );
        Ok(refreshed)
    }

    async fn execute_authed_with_single_refresh<B: Serialize + Sync>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<reqwest::Response, TransportError> {
        let initial_token = self.current_access_token();
        let resp = self
            .execute_once(
                method.clone(),
                url.clone(),
                body,
                initial_token.as_ref(),
                idempotency_key,
            )
            .await?;

        if resp.status() != StatusCode::UNAUTHORIZED {
            return Ok(resp);
        }

        self.ensure_token_refreshed_on_401(resp, initial_token.as_ref())
            .await?;

        let refreshed_token = self.current_access_token();
        let retry_resp = self
            .execute_once(method, url, body, refreshed_token.as_ref(), idempotency_key)
            .await?;
        if retry_resp.status() == StatusCode::UNAUTHORIZED {
            let retry_err = parse_error_response(retry_resp).await;
            if is_terminal_session_error(retry_err.code()) {
                self.clear_local_session();
            }
            return Err(retry_err);
        }
        Ok(retry_resp)
    }

    async fn ensure_token_refreshed_on_401(
        &self,
        resp: reqwest::Response,
        initial_token: Option<&SecretString>,
    ) -> Result<(), TransportError> {
        let err = parse_error_response(resp).await;
        match err.code() {
            CoreErrorCode::SessionRevoked | CoreErrorCode::SessionCompromised => {
                self.clear_local_session();
                return Err(err);
            }
            CoreErrorCode::Unauthenticated => {
                debug!(
                    target: "core_sdk::transport::http_client",
                    "received 401 UNAUTHENTICATED; attempting single automatic refresh"
                );
            }
            _ => return Err(err),
        }

        let _refresh_guard = self.refresh_lock.lock().await;
        let maybe_rotated = self.current_access_token();
        let token_changed = match (initial_token, &maybe_rotated) {
            (Some(old), Some(cur)) => old.expose() != cur.expose(),
            (None, Some(_)) => true,
            _ => false,
        };
        if !token_changed {
            self.refresh_tokens_locked().await?;
        }
        Ok(())
    }

    async fn execute_once<B: Serialize + Sync>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
        bearer_token: Option<&SecretString>,
        idempotency_key: Option<&str>,
    ) -> Result<reqwest::Response, TransportError> {
        let mut headers = HeaderMap::new();
        if let Some(token) = bearer_token {
            let header_val =
                HeaderValue::from_str(&format!("Bearer {}", token.expose())).map_err(|err| {
                    TransportError::new(
                        CoreErrorCode::InvalidInput,
                        format!("invalid authorization header: {err}"),
                    )
                })?;
            headers.insert(AUTHORIZATION, header_val);
        }
        if let Some(key) = idempotency_key {
            let val = HeaderValue::from_str(key).map_err(|err| {
                TransportError::new(
                    CoreErrorCode::InvalidInput,
                    format!("invalid Idempotency-Key header: {err}"),
                )
            })?;
            headers.insert(HeaderName::from_static("idempotency-key"), val);
        }

        let mut req_builder = self.client.request(method, url).headers(headers);
        if let Some(json_body) = body {
            req_builder = req_builder
                .header(CONTENT_TYPE, "application/json")
                .json(json_body);
        }

        req_builder.send().await.map_err(|err| {
            let code = if err.is_timeout() || err.is_connect() {
                CoreErrorCode::ServiceUnavailable
            } else {
                CoreErrorCode::Internal
            };
            TransportError::new(code, format!("http request failed: {err}"))
        })
    }
}

const fn is_terminal_session_error(code: CoreErrorCode) -> bool {
    matches!(
        code,
        CoreErrorCode::SessionRevoked | CoreErrorCode::SessionCompromised
    )
}

async fn parse_json_response<T: DeserializeOwned>(
    resp: reqwest::Response,
) -> Result<T, TransportError> {
    if !resp.status().is_success() {
        return Err(parse_error_response(resp).await);
    }
    resp.json::<T>().await.map_err(|err| {
        TransportError::new(
            CoreErrorCode::Internal,
            format!("failed to decode JSON response: {err}"),
        )
    })
}

async fn parse_empty_response(resp: reqwest::Response) -> Result<(), TransportError> {
    if !resp.status().is_success() {
        return Err(parse_error_response(resp).await);
    }
    Ok(())
}

async fn parse_error_response(resp: reqwest::Response) -> TransportError {
    let status = resp.status();
    let header_retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    let body_text = resp.text().await.unwrap_or_default();
    if let Ok(parsed) = serde_json::from_str::<ApiErrorEnvelope>(&body_text) {
        let code = parsed
            .error_code
            .as_deref()
            .and_then(CoreErrorCode::from_str_code)
            .unwrap_or_else(|| CoreErrorCode::from_http_status(status.as_u16()));
        let retry_secs = parsed.retry_after_secs.or(header_retry_after);
        let msg = parsed
            .message
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        return TransportError::new(code, msg)
            .with_retry_after_ms(retry_secs.map(|s| s.saturating_mul(1_000)));
    }

    let code = CoreErrorCode::from_http_status(status.as_u16());
    TransportError::new(code, format!("HTTP {}", status.as_u16()))
        .with_retry_after_ms(header_retry_after.map(|s| s.saturating_mul(1_000)))
}
