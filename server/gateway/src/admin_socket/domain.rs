//! Pure Functional Core for admin socket command parsing, formatting & status computation.

use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use super::types::AdminCommand;

/// Structured HTTP error tuple `(status_code, reason_phrase, error_code, message)`.
pub(crate) type AdminHttpError = (u16, &'static str, &'static str, &'static str);

/// Parses `(method, path)` into a validated [`AdminCommand`].
pub(crate) fn parse_admin_command(
    method: &str,
    path: &str,
) -> Result<AdminCommand, AdminHttpError> {
    match (method, path) {
        ("GET", "/admin/v1/stats") => Ok(AdminCommand::Stats),
        ("POST", "/admin/v1/config/reload") => Ok(AdminCommand::ConfigReload),
        ("POST", p) => parse_post_command(p),
        _ => Err((
            405,
            "Method Not Allowed",
            "INVALID_INPUT",
            "Unsupported method",
        )),
    }
}

/// Parses the `METHOD PATH` tokens from a raw HTTP/1.1 request line.
pub(crate) fn parse_request_line(request_line: &str) -> Option<(&str, &str)> {
    let mut parts = request_line.split_whitespace();
    Some((parts.next()?, parts.next()?))
}

/// Parses a boolean environment flag (`true`/`1`/`yes` vs `false`/`0`/`no`).
pub(crate) fn parse_bool_flag(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

/// Computes non-negative server uptime in seconds from wall timestamps.
pub(crate) fn compute_uptime_secs(now_secs: i64, started_at_secs: i64) -> u64 {
    u64::try_from(now_secs.saturating_sub(started_at_secs)).unwrap_or(0)
}

/// Serializes a successful admin JSON payload into `(200, "OK", json)`.
pub(crate) fn serialize_ok<T: Serialize>(value: &T) -> (u16, &'static str, String) {
    match serde_json::to_string(value) {
        Ok(json_body) => (200, "OK", json_body),
        Err(_) => json_error(
            500,
            "Internal Server Error",
            "INTERNAL",
            "Serialization error",
        ),
    }
}

/// Builds a standardized JSON error tuple for the local admin socket.
pub(crate) fn json_error(
    status: u16,
    reason: &'static str,
    error_code: &str,
    message: &str,
) -> (u16, &'static str, String) {
    let body = json!({
        "error_code": error_code,
        "message": message,
    })
    .to_string();
    (status, reason, body)
}

/// Formats a minimal HTTP/1.1 JSON response header block.
pub(crate) fn format_http_header(status: u16, reason: &str, content_length: usize) -> String {
    format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {content_length}\r\n\
         Connection: close\r\n\r\n"
    )
}

fn parse_post_command(path: &str) -> Result<AdminCommand, AdminHttpError> {
    if let Some(rest) = path.strip_prefix("/admin/v1/users/") {
        if let Some(uid_str) = rest.strip_suffix("/kick") {
            let user_id = parse_uuid(uid_str, "Invalid user UUID")?;
            return Ok(AdminCommand::KickUser(user_id));
        }
        if let Some(uid_str) = rest.strip_suffix("/reset-password-token") {
            let user_id = parse_uuid(uid_str, "Invalid user UUID")?;
            return Ok(AdminCommand::ResetPasswordToken(user_id));
        }
    }
    if let Some(rest) = path.strip_prefix("/admin/v1/devices/")
        && let Some(did_str) = rest.strip_suffix("/revoke")
    {
        let device_id = parse_uuid(did_str, "Invalid device UUID")?;
        return Ok(AdminCommand::RevokeDevice(device_id));
    }
    Err((404, "Not Found", "NOT_FOUND", "Unknown admin endpoint"))
}

fn parse_uuid(raw: &str, msg: &'static str) -> Result<Uuid, AdminHttpError> {
    Uuid::parse_str(raw).map_err(|_| (400, "Bad Request", "INVALID_INPUT", msg))
}
