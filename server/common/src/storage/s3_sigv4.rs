//! AWS `SigV4` presigned `PUT` signer supporting both real `x-amz-content-sha256` payload
//! digests and `UNSIGNED-PAYLOAD` without `rusty-s3`'s hardcoded payload mismatch.

use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use ring::hmac;
use rusty_s3::{Bucket, Credentials};
use sha2::{Digest as _, Sha256};
use url::Url;
use zeroize::Zeroizing;

use crate::error::AppError;

const SIGNED_HEADERS: &str = "content-length;host;x-amz-content-sha256";
const UNSIGNED_PAYLOAD: &str = "UNSIGNED-PAYLOAD";

/// Signs an S3 `PUT` presigned URL whose `CanonicalRequest` `HashedPayload` matches
/// `content_sha256` (either 64-hex SHA-256 or `"UNSIGNED-PAYLOAD"`).
pub(super) fn presign_put_url(
    bucket: &Bucket,
    creds: &Credentials,
    object_key: &str,
    content_length: u64,
    content_sha256: &str,
    expires_in_secs: u64,
    now: DateTime<Utc>,
) -> Result<String, AppError> {
    let mut url = bucket.object_url(object_key);
    let host_header = resolve_host_header(&url)?;
    let yyyymmdd = now.format("%Y%m%d").to_string();
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let credential = format!(
        "{}/{yyyymmdd}/{}/s3/aws4_request",
        creds.key(),
        bucket.region()
    );
    let expires_str = expires_in_secs.clamp(60, 900).to_string();

    let canonical_query = build_canonical_query(
        &credential,
        &amz_date,
        &expires_str,
        creds.token().filter(|tok| !tok.is_empty()),
    );
    let canonical_request = build_canonical_put_request(
        url.path(),
        &canonical_query,
        content_length,
        &host_header,
        content_sha256,
    );
    let sig_hex = sign_canonical_request(
        creds.secret(),
        &yyyymmdd,
        &amz_date,
        bucket.region(),
        &canonical_request,
    );

    let final_query = format!("{canonical_query}&X-Amz-Signature={sig_hex}");
    url.set_query(Some(&final_query));
    Ok(url.to_string())
}

fn resolve_host_header(url: &Url) -> Result<String, AppError> {
    let host = url.host_str().ok_or_else(|| AppError::InvalidInput {
        message: "presign target URL missing host".to_owned(),
    })?;
    match (url.scheme(), url.port()) {
        ("http" | "https", None) | ("http", Some(80)) | ("https", Some(443)) => Ok(host.to_owned()),
        ("http" | "https", Some(port)) => Ok(format!("{host}:{port}")),
        _ => Err(AppError::InvalidInput {
            message: "unsupported S3 URL scheme".to_owned(),
        }),
    }
}

fn build_canonical_query(
    credential: &str,
    amz_date: &str,
    expires_str: &str,
    security_token: Option<&str>,
) -> String {
    let mut params = Vec::with_capacity(6);
    params.push(("X-Amz-Algorithm", "AWS4-HMAC-SHA256"));
    params.push(("X-Amz-Credential", credential));
    params.push(("X-Amz-Date", amz_date));
    params.push(("X-Amz-Expires", expires_str));
    if let Some(tok) = security_token {
        params.push(("X-Amz-Security-Token", tok));
    }
    params.push(("X-Amz-SignedHeaders", SIGNED_HEADERS));

    let mut out = String::with_capacity(256);
    for (idx, (key, val)) in params.into_iter().enumerate() {
        if idx > 0 {
            out.push('&');
        }
        percent_encode_component(key, &mut out);
        out.push('=');
        percent_encode_component(val, &mut out);
    }
    out
}

fn build_canonical_put_request(
    path: &str,
    canonical_query: &str,
    content_length: u64,
    host_header: &str,
    content_sha256: &str,
) -> String {
    let payload_digest = if content_sha256 == UNSIGNED_PAYLOAD {
        UNSIGNED_PAYLOAD
    } else {
        content_sha256.trim()
    };
    format!(
        "PUT\n{path}\n{canonical_query}\ncontent-length:{content_length}\nhost:{host_header}\nx-amz-content-sha256:{payload_digest}\n\n{SIGNED_HEADERS}\n{payload_digest}"
    )
}

fn sign_canonical_request(
    secret: &str,
    yyyymmdd: &str,
    amz_date: &str,
    region: &str,
    canonical_request: &str,
) -> String {
    let canonical_hash = hex::encode(Sha256::digest(canonical_request.as_bytes()));
    let scope = format!("{yyyymmdd}/{region}/s3/aws4_request");
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{canonical_hash}");

    let mut aws4_secret = Zeroizing::new(String::with_capacity(4 + secret.len()));
    aws4_secret.push_str("AWS4");
    aws4_secret.push_str(secret);

    let k_date = hmac_sha256(aws4_secret.as_bytes(), yyyymmdd.as_bytes());
    let k_region = hmac_sha256(k_date.as_ref(), region.as_bytes());
    let k_service = hmac_sha256(k_region.as_ref(), b"s3");
    let k_signing = hmac_sha256(k_service.as_ref(), b"aws4_request");
    let signature = hmac_sha256(k_signing.as_ref(), string_to_sign.as_bytes());
    hex::encode(signature.as_ref())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> hmac::Tag {
    let signing_key = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&signing_key, data)
}

fn percent_encode_component(raw: &str, out: &mut String) {
    for byte in raw.as_bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(char::from(*byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
}
