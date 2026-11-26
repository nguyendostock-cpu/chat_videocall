//! Strict 3-condition origin guard for attaching `Authorization: Bearer <jwt>` exclusively to
//! same-origin Gateway `LocalFs` media streaming endpoints (`ATT-04`, `HRK-W51-03`).
//!
//! Prevents both:
//! 1. Leaking user JWTs to third-party S3 / R2 object storage origins;
//! 2. Sending dual authentication (`Bearer` + AWS `SigV4` query parameters) when S3/MinIO sits
//!    behind a shared reverse-proxy origin, which causes `400 InvalidArgument`.

use reqwest::header::HeaderValue;
use url::{Host, Url};

use crate::transport::{CoreErrorCode, HttpClient, TransportError};

/// Returns `true` iff `target` is a Gateway `LocalFs` media stream endpoint matching ALL rules:
/// 1. Exact same `(scheme, host, port_or_known_default)` as `gateway_base`;
/// 2. Path starts with `"/api/v1/media/"` and contains no traversal/separator encodings
///    (`..`, `\`, `%2e`, `%2f`, `%5c`, `%00`);
/// 3. Query string does NOT contain AWS `SigV4` parameters `X-Amz-Signature` or `X-Amz-Credential`
///    (case-insensitive).
#[must_use]
pub fn is_gateway_media_stream_url(gateway_base: &Url, target: &Url) -> bool {
    if !same_origin(gateway_base, target) {
        return false;
    }
    let path = target.path();
    if !path.starts_with("/api/v1/media/") || has_unsafe_path_sequence(path) {
        return false;
    }
    let has_sigv4 = target.query_pairs().any(|(k, _)| {
        k.eq_ignore_ascii_case("x-amz-signature") || k.eq_ignore_ascii_case("x-amz-credential")
    });
    !has_sigv4
}

fn has_unsafe_path_sequence(path: &str) -> bool {
    if path.contains("..") || path.contains('\\') || path.contains('\0') {
        return true;
    }
    let lower = path.to_ascii_lowercase();
    lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c") || lower.contains("%00")
}

fn same_origin(a: &Url, b: &Url) -> bool {
    if !a.scheme().eq_ignore_ascii_case(b.scheme()) {
        return false;
    }
    if a.port_or_known_default() != b.port_or_known_default() {
        return false;
    }
    match (a.host(), b.host()) {
        (Some(Host::Domain(da)), Some(Host::Domain(db))) => da.eq_ignore_ascii_case(db),
        (Some(Host::Ipv4(ia)), Some(Host::Ipv4(ib))) => ia == ib,
        (Some(Host::Ipv6(ia)), Some(Host::Ipv6(ib))) => ia == ib,
        _ => false,
    }
}

/// Resolves an `Authorization: Bearer <token>` header ONLY when `target_url` satisfies
/// [`is_gateway_media_stream_url`] against `http.base_url()`.
pub(super) async fn maybe_gateway_bearer_header(
    http: &HttpClient,
    target_url: &str,
) -> Result<Option<HeaderValue>, TransportError> {
    let Ok(parsed) = Url::parse(target_url) else {
        return Ok(None);
    };
    if !is_gateway_media_stream_url(http.base_url(), &parsed) {
        return Ok(None);
    }
    let token = http.ensure_valid_access_token().await?;
    let raw = format!("Bearer {}", token.expose());
    let val = HeaderValue::from_str(&raw).map_err(|err| {
        TransportError::new(
            CoreErrorCode::Internal,
            format!("failed to encode gateway bearer header: {err}"),
        )
    })?;
    Ok(Some(val))
}

#[cfg(test)]
#[path = "origin_auth_tests.rs"]
mod tests;
