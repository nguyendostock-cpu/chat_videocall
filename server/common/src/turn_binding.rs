//! TURN ephemeral credential IP-binding claim (`SEC-G2-L01`, `api-design.md` §3.2 F).
//!
//! Produces Zero-PII 8-hex IP/subnet binding tags (`<unix_exp>:<user_id>:<ip_hash_8hex>`)
//! so ephemeral `coturn` credentials cannot be trivially redistributed across unrelated
//! networks while never embedding raw client IP addresses in TURN usernames or logs.

use std::net::IpAddr;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ring::hmac;
use uuid::Uuid;
use zeroize::Zeroize;

use crate::error::AppError;
use crate::security::Redacted;

/// Length of the Zero-PII lowercase hex IP binding tag appended to TURN usernames (`4` bytes).
pub const TURN_IP_HASH_HEX_LEN: usize = 8;

/// Domain-separation prefix used when no custom `TURN_IP_BINDING_SALT` is configured.
const DEFAULT_IP_BINDING_DOMAIN: &[u8] = b"chat-turn-ip-binding-v1";

/// Granularity used when hashing a client IP address into a TURN `ip_binding` claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TurnIpBindingScope {
    /// Binds strictly to the canonical client IP address (IPv4-mapped IPv6 normalized to IPv4).
    ExactIp,
    /// Binds to the client's `/24` IPv4 or `/56` IPv6 prefix to tolerate mobile NAT churn.
    SubnetPrefix,
}

/// Zero-PII IP-binding claim embedded in an ephemeral TURN credential (`SEC-G2-L01`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnIpBindingClaim {
    /// 8-character lowercase hex digest derived from `HMAC-SHA256(salt, normalized_ip)`.
    pub ip_hash_hex: String,
    /// Scope used to derive `ip_hash_hex`.
    pub scope: TurnIpBindingScope,
}

/// Parsed fields extracted from an ephemeral TURN `username`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTurnUsername {
    pub expires_at_unix_secs: i64,
    pub user_id: Uuid,
    pub ip_binding_hash: Option<String>,
}

/// Complete ephemeral `coturn` credential bundle with optional `ip_binding` claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EphemeralTurnCredential {
    pub username: String,
    pub credential: Redacted<String>,
    pub expires_at_unix_secs: i64,
    pub ip_binding: Option<TurnIpBindingClaim>,
}

/// Computes a Zero-PII 8-hex-char IP-binding digest for `client_ip` (`SEC-G2-L01`).
#[must_use]
pub fn compute_turn_ip_binding(
    client_ip: IpAddr,
    salt: Option<&Redacted<String>>,
    scope: TurnIpBindingScope,
) -> TurnIpBindingClaim {
    let key_bytes = salt
        .map(|s| s.expose().trim().as_bytes())
        .filter(|b| !b.is_empty())
        .unwrap_or(DEFAULT_IP_BINDING_DOMAIN);
    let key = hmac::Key::new(hmac::HMAC_SHA256, key_bytes);
    let canonical = canonicalize_ip_scope(client_ip, scope);
    let tag = hmac::sign(&key, &canonical);
    let prefix = tag.as_ref().get(..4).unwrap_or(&[]);
    TurnIpBindingClaim {
        ip_hash_hex: hex::encode(prefix),
        scope,
    }
}

/// Formats a `coturn` ephemeral username with optional `:ip_hash_8hex` binding suffix.
#[must_use]
pub fn format_turn_username(
    expires_at_unix_secs: i64,
    user_id: Uuid,
    ip_binding: Option<&TurnIpBindingClaim>,
) -> String {
    match ip_binding {
        Some(claim) => format!("{expires_at_unix_secs}:{user_id}:{}", claim.ip_hash_hex),
        None => format!("{expires_at_unix_secs}:{user_id}"),
    }
}

/// Mints a `coturn` HMAC-SHA1 ephemeral credential with optional `ip_binding` claim.
pub fn issue_ephemeral_turn_credential(
    shared_secret: &Redacted<String>,
    user_id: Uuid,
    now_unix_secs: i64,
    ttl_secs: u64,
    client_ip: Option<IpAddr>,
    ip_binding_salt: Option<&Redacted<String>>,
    scope: TurnIpBindingScope,
) -> Result<EphemeralTurnCredential, AppError> {
    let secret = shared_secret.expose().trim();
    if secret.is_empty() {
        return Err(AppError::ExternalUnavailable {
            service: "turn_credentials",
        });
    }
    let ttl_i64 = i64::try_from(ttl_secs).map_err(|_| AppError::InvalidInput {
        message: "TURN ttl_secs overflow".to_owned(),
    })?;
    let expires_at = now_unix_secs.saturating_add(ttl_i64);
    let ip_binding = client_ip.map(|ip| compute_turn_ip_binding(ip, ip_binding_salt, scope));
    let username = format_turn_username(expires_at, user_id, ip_binding.as_ref());
    let credential = compute_turn_hmac_sha1_base64(secret, &username);

    Ok(EphemeralTurnCredential {
        username,
        credential,
        expires_at_unix_secs: expires_at,
        ip_binding,
    })
}

/// Parses an ephemeral TURN username of the form `<unix_exp>:<user_id>[:<ip_hash_8hex>]`.
pub fn parse_turn_username(username: &str) -> Result<ParsedTurnUsername, AppError> {
    let mut parts = username.split(':');
    let exp_raw = parts.next().ok_or_else(|| AppError::InvalidInput {
        message: "TURN username missing expiry timestamp".to_owned(),
    })?;
    let user_raw = parts.next().ok_or_else(|| AppError::InvalidInput {
        message: "TURN username missing user_id".to_owned(),
    })?;
    let ip_hash = parts.next();
    if parts.next().is_some() {
        return Err(AppError::InvalidInput {
            message: "TURN username contains unexpected extra segments".to_owned(),
        });
    }

    let expires_at_unix_secs: i64 = exp_raw.parse().map_err(|_| AppError::InvalidInput {
        message: "TURN username expiry must be an integer timestamp".to_owned(),
    })?;
    let user_id = Uuid::parse_str(user_raw).map_err(|_| AppError::InvalidInput {
        message: "TURN username user_id must be a valid UUID".to_owned(),
    })?;
    let ip_binding_hash = match ip_hash {
        Some(tag) => {
            if !is_valid_ip_hash_hex(tag) {
                return Err(AppError::InvalidInput {
                    message: "TURN username ip_binding hash must be 8 lowercase hex characters"
                        .to_owned(),
                });
            }
            Some(tag.to_owned())
        }
        None => None,
    };

    Ok(ParsedTurnUsername {
        expires_at_unix_secs,
        user_id,
        ip_binding_hash,
    })
}

/// Verifies in constant time that a TURN username's `ip_binding` claim matches `client_ip`
/// and has not expired at `now_unix_secs`.
pub fn verify_turn_username_ip_binding(
    username: &str,
    client_ip: IpAddr,
    now_unix_secs: i64,
    salt: Option<&Redacted<String>>,
    scope: TurnIpBindingScope,
) -> Result<bool, AppError> {
    let parsed = parse_turn_username(username)?;
    if parsed.expires_at_unix_secs <= now_unix_secs {
        return Ok(false);
    }
    let Some(actual_hex) = parsed.ip_binding_hash else {
        return Ok(false);
    };
    let expected = compute_turn_ip_binding(client_ip, salt, scope);
    Ok(constant_time_eq(
        actual_hex.as_bytes(),
        expected.ip_hash_hex.as_bytes(),
    ))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn compute_turn_hmac_sha1_base64(secret: &str, username: &str) -> Redacted<String> {
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret.as_bytes());
    let tag = hmac::sign(&key, username.as_bytes());
    let mut raw = tag.as_ref().to_vec();
    let encoded = STANDARD.encode(&raw);
    raw.zeroize();
    Redacted::new(encoded)
}

fn canonicalize_ip_scope(ip: IpAddr, scope: TurnIpBindingScope) -> Vec<u8> {
    let normalized = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        IpAddr::V4(v4) => IpAddr::V4(v4),
    };
    let mut buf = Vec::with_capacity(18);
    match (normalized, scope) {
        (IpAddr::V4(v4), TurnIpBindingScope::ExactIp) => {
            buf.push(4);
            buf.push(32);
            buf.extend_from_slice(&v4.octets());
        }
        (IpAddr::V4(v4), TurnIpBindingScope::SubnetPrefix) => {
            let [a, b, c, _] = v4.octets();
            buf.push(4);
            buf.push(24);
            buf.extend_from_slice(&[a, b, c, 0]);
        }
        (IpAddr::V6(v6), TurnIpBindingScope::ExactIp) => {
            buf.push(6);
            buf.push(128);
            buf.extend_from_slice(&v6.octets());
        }
        (IpAddr::V6(v6), TurnIpBindingScope::SubnetPrefix) => {
            let mut octets = v6.octets();
            if let Some(tail) = octets.get_mut(7..) {
                tail.fill(0);
            }
            buf.push(6);
            buf.push(56);
            buf.extend_from_slice(&octets);
        }
    }
    buf
}

fn is_valid_ip_hash_hex(tag: &str) -> bool {
    tag.len() == TURN_IP_HASH_HEX_LEN
        && tag
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
#[path = "turn_binding_tests.rs"]
mod tests;
