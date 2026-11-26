//! Pure Functional Core for typed conversation preview encoding, anti-spoofing sanitization,
//! and legacy orphan preview self-healing (`Sub-Wave 5.1A`, `message-preview-architecture.md` §4).

use serde_json::Value;
use uuid::Uuid;

/// Structured preview envelope prefix (`US` control char + `p1|`) never emitted for plain `TEXT`.
pub const PREVIEW_SENTINEL: &str = "\u{001F}p1|";
/// Maximum Unicode scalar values preserved for a plain `TEXT` conversation preview.
pub const MAX_PREVIEW_CHARS: usize = 120;
/// Maximum Unicode scalar values preserved for the trailing free-text field in a structured token.
pub const MAX_STRUCTURED_TAIL_CHARS: usize = 96;

/// Pure input describing the latest message candidate of a conversation.
#[derive(Debug, Clone, Copy, Default)]
pub struct PreviewInput<'a> {
    pub msg_type: &'a str,
    pub body_text: Option<&'a str>,
    pub metadata_json: Option<&'a str>,
    pub sender_id: Option<&'a str>,
    pub current_user_id: Option<&'a str>,
    pub revoked: bool,
    pub media_mime_fallback: Option<&'a str>,
    pub media_file_name_fallback: Option<&'a str>,
    pub target_display_name: Option<&'a str>,
}

/// Encodes a message candidate into `conversations.last_message_preview` in deterministic 9-step
/// order: `revoked` -> `CALL_EVENT` -> `MEDIA` -> `SYSTEM_GROUP` -> `SYNC_GAP/EPOCH_RESET` ->
/// sanitized `TEXT` -> `e2ee_desync` -> `e2ee` encrypted -> `None`.
#[must_use]
pub fn encode_message_preview(input: &PreviewInput<'_>) -> Option<String> {
    if input.revoked {
        return Some(format!("{PREVIEW_SENTINEL}revoked"));
    }
    match input.msg_type {
        "CALL_EVENT" => Some(encode_call_event_preview(input)),
        "MEDIA" => Some(encode_media_preview(input)),
        "SYSTEM_GROUP" => Some(encode_system_group_preview(input)),
        "SYSTEM_SYNC_GAP" => Some(format!("{PREVIEW_SENTINEL}marker|sync_gap")),
        "SYSTEM_EPOCH_RESET" => Some(format!("{PREVIEW_SENTINEL}marker|epoch_reset")),
        _ => encode_text_or_e2ee_preview(input),
    }
}

/// Replaces control chars, `U+2028`/`U+2029`, and Bidi overrides/isolates (`U+202A..=U+202E`,
/// `U+2066..=U+2069`) with spaces, collapses whitespace, trims, and truncates to `max_chars` + `'…'`.
#[must_use]
pub fn sanitize_single_line(raw: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let (mut out, mut count, mut pending_space) = (String::new(), 0_usize, false);
    for ch in raw.chars() {
        if is_forbidden_preview_char(ch) || ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            if !push_bounded(&mut out, &mut count, max_chars, ' ') {
                return out;
            }
            pending_space = false;
        }
        if !push_bounded(&mut out, &mut count, max_chars, ch) {
            return out;
        }
    }
    out
}

/// Classifies a media attachment into `image`, `video`, `audio`, or `file` (MIME then extension).
#[must_use]
pub fn classify_media_kind(mime_type: Option<&str>, file_name: Option<&str>) -> &'static str {
    if let Some(mime) = mime_type.map(str::trim).filter(|m| !m.is_empty()) {
        let lower = mime.to_ascii_lowercase();
        for (prefix, kind) in [
            ("image/", "image"),
            ("video/", "video"),
            ("audio/", "audio"),
        ] {
            if lower.starts_with(prefix) {
                return kind;
            }
        }
    }
    let Some(ext) = file_name
        .map(str::trim)
        .and_then(|n| n.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
    else {
        return "file";
    };
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "heif" | "avif" | "svg" => {
            "image"
        }
        "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" | "3gp" => "video",
        "mp3" | "ogg" | "opus" | "wav" | "m4a" | "aac" | "flac" | "amr" | "weba" => "audio",
        _ => "file",
    }
}

/// Returns `true` if `raw` parses as a raw UUID token (blocked from leaking into UI previews).
#[must_use]
pub fn looks_like_raw_uuid(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty() && Uuid::parse_str(trimmed).is_ok()
}

/// Heals an orphan legacy `last_message_preview` when a room has 0 rows in `messages` (`MED-W51-01`).
#[must_use]
pub fn heal_orphan_legacy_preview(raw: &str) -> Option<String> {
    if raw.starts_with(PREVIEW_SENTINEL) {
        return None;
    }
    let trimmed = raw.trim();
    match trimmed {
        "[Cuộc gọi]" => return Some(format!("{PREVIEW_SENTINEL}call|unk|unk|unk|0")),
        "[Tệp đính kèm]" => return Some(format!("{PREVIEW_SENTINEL}media|file|")),
        "[Thông báo nhóm]" => return Some(format!("{PREVIEW_SENTINEL}sys|other|")),
        "Tin nhắn đã bị thu hồi" => return Some(format!("{PREVIEW_SENTINEL}revoked")),
        _ => {}
    }
    heal_legacy_call_json(trimmed)
}

/// Extracts `system_event.target_user_id` from `metadata_json` if present and non-empty.
#[must_use]
pub fn extract_system_event_target_user_id(metadata_json: &str) -> Option<String> {
    let root = parse_json_object(metadata_json)?;
    json_str(root.get("system_event")?, "target_user_id").map(ToOwned::to_owned)
}

/// Returns `true` if `metadata_json` lacks `media.mime_type` or `media.file_name`.
#[must_use]
pub fn media_metadata_needs_cache_fallback(metadata_json: &str) -> bool {
    let Some(root) = parse_json_object(metadata_json) else {
        return true;
    };
    let Some(media) = root.get("media") else {
        return true;
    };
    json_str(media, "mime_type").is_none() || json_str(media, "file_name").is_none()
}

fn push_bounded(out: &mut String, count: &mut usize, max_chars: usize, ch: char) -> bool {
    if *count >= max_chars {
        out.push('…');
        return false;
    }
    out.push(ch);
    *count = count.saturating_add(1);
    true
}

fn is_forbidden_preview_char(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
        )
}

fn encode_call_event_preview(input: &PreviewInput<'_>) -> String {
    let meta_val = input.metadata_json.and_then(parse_json_object).filter(|v| {
        ["call_id", "media_kind", "outcome", "duration_secs"]
            .iter()
            .any(|k| v.get(*k).is_some())
    });
    let body_val = input.body_text.and_then(parse_json_object);
    let src = meta_val.as_ref().or(body_val.as_ref());

    let media = src
        .and_then(|v| json_str(v, "media_kind"))
        .map_or("unk", |s| match_call_token(s, CALL_MEDIA_TABLE, false));
    let outcome = src
        .and_then(|v| json_str(v, "outcome"))
        .map_or("unk", |s| match_call_token(s, CALL_OUTCOME_TABLE, false));
    let raw_dur = src
        .and_then(|v| v.get("duration_secs").and_then(Value::as_u64))
        .unwrap_or(0);
    let dur = if outcome == "completed" { raw_dur } else { 0 };
    let dir = resolve_call_direction(input.sender_id, input.current_user_id);
    format!("{PREVIEW_SENTINEL}call|{media}|{outcome}|{dir}|{dur}")
}

fn encode_media_preview(input: &PreviewInput<'_>) -> String {
    let root = input.metadata_json.and_then(parse_json_object);
    let media_obj = root.as_ref().and_then(|v| v.get("media"));
    let mime = media_obj
        .and_then(|m| json_str(m, "mime_type"))
        .or(input.media_mime_fallback);
    let name = media_obj
        .and_then(|m| json_str(m, "file_name"))
        .or(input.media_file_name_fallback);
    let kind = classify_media_kind(mime, name);
    let caption = input
        .body_text
        .map(|b| sanitize_single_line(b, MAX_STRUCTURED_TAIL_CHARS))
        .filter(|s| !s.is_empty());
    let tail = if kind == "file" {
        caption.or_else(|| sanitize_safe_label(name))
    } else {
        caption
    }
    .unwrap_or_default();
    format!("{PREVIEW_SENTINEL}media|{kind}|{tail}")
}

fn encode_system_group_preview(input: &PreviewInput<'_>) -> String {
    let root = input.metadata_json.and_then(parse_json_object);
    let sys_obj = root.as_ref().and_then(|v| v.get("system_event"));
    let kind = normalize_system_event_kind(
        sys_obj
            .and_then(|s| json_str(s, "event_kind"))
            .unwrap_or(""),
    );
    let arg = match kind {
        "updated" => sanitize_safe_label(sys_obj.and_then(|s| json_str(s, "new_title"))),
        "member_added" | "member_removed" => sanitize_safe_label(input.target_display_name),
        _ => None,
    }
    .unwrap_or_default();
    format!("{PREVIEW_SENTINEL}sys|{kind}|{arg}")
}

fn encode_text_or_e2ee_preview(input: &PreviewInput<'_>) -> Option<String> {
    if let Some(raw) = input.body_text {
        let sanitized = sanitize_single_line(raw, MAX_PREVIEW_CHARS);
        if !sanitized.is_empty() {
            return Some(sanitized);
        }
    }
    let root = input.metadata_json.and_then(parse_json_object);
    if root.as_ref().is_some_and(|v| json_bool(v, "e2ee_desync")) {
        return Some(format!("{PREVIEW_SENTINEL}e2ee|desync"));
    }
    root.as_ref()
        .is_some_and(|v| json_bool(v, "e2ee"))
        .then(|| format!("{PREVIEW_SENTINEL}e2ee|encrypted"))
}

fn heal_legacy_call_json(trimmed: &str) -> Option<String> {
    let (media, mut outcome, raw_dur) =
        if let Some(obj) = parse_json_object(trimmed).filter(|v| v.get("call_id").is_some()) {
            (
                json_str(&obj, "media_kind")
                    .map_or("unk", |s| match_call_token(s, CALL_MEDIA_TABLE, false)),
                json_str(&obj, "outcome")
                    .map_or("unk", |s| match_call_token(s, CALL_OUTCOME_TABLE, false)),
                obj.get("duration_secs")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            )
        } else if is_truncated_legacy_call_json(trimmed) {
            (
                extract_json_str(trimmed, "media_kind")
                    .map_or("unk", |s| match_call_token(s, CALL_MEDIA_TABLE, true)),
                extract_json_str(trimmed, "outcome")
                    .map_or("unk", |s| match_call_token(s, CALL_OUTCOME_TABLE, true)),
                extract_json_u64(trimmed, "duration_secs").unwrap_or(0),
            )
        } else {
            return None;
        };
    if outcome == "unk" && raw_dur > 0 {
        outcome = "completed";
    }
    let dur = if outcome == "completed" { raw_dur } else { 0 };
    Some(format!(
        "{PREVIEW_SENTINEL}call|{media}|{outcome}|unk|{dur}"
    ))
}

fn is_truncated_legacy_call_json(trimmed: &str) -> bool {
    let Some(rest) = trimmed
        .strip_prefix('{')
        .map(str::trim_start)
        .and_then(|s| {
            s.strip_prefix("\"call_id\"")
                .or_else(|| s.strip_prefix("'call_id'"))
        })
        .map(str::trim_start)
    else {
        return false;
    };
    rest.starts_with(':')
        && (trimmed.ends_with('…')
            || trimmed.ends_with("...")
            || ["duration_secs", "ended_at_ms", "media_kind", "outcome"]
                .iter()
                .any(|k| trimmed.contains(k)))
}

fn sanitize_safe_label(raw: Option<&str>) -> Option<String> {
    let cleaned = sanitize_single_line(raw?, MAX_STRUCTURED_TAIL_CHARS);
    (!cleaned.is_empty() && !cleaned.starts_with('{') && !looks_like_raw_uuid(&cleaned))
        .then_some(cleaned)
}

fn parse_json_object(raw: &str) -> Option<Value> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .filter(Value::is_object)
}

fn json_str<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn json_bool(val: &Value, key: &str) -> bool {
    val.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn resolve_call_direction(sender_id: Option<&str>, current_user_id: Option<&str>) -> &'static str {
    match (
        sender_id.map(str::trim).filter(|s| !s.is_empty()),
        current_user_id.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(s), Some(me)) if s == me => "out",
        (Some(_), Some(_)) => "in",
        _ => "unk",
    }
}

const CALL_MEDIA_TABLE: &[(&str, &str)] = &[("audio", "audio"), ("video", "video")];
const CALL_OUTCOME_TABLE: &[(&str, &str)] = &[
    ("completed", "completed"),
    ("missed", "missed"),
    ("canceled", "canceled"),
    ("cancelled", "canceled"),
    ("rejected", "rejected"),
    ("declined", "rejected"),
];

fn match_call_token(raw: &str, table: &[(&str, &'static str)], prefix: bool) -> &'static str {
    let trimmed = if prefix {
        raw.trim().trim_end_matches(['…', '.'])
    } else {
        raw.trim()
    };
    let lower = trimmed.to_ascii_lowercase();
    table
        .iter()
        .find(|(k, _)| lower == *k || (prefix && lower.len() >= 3 && k.starts_with(&lower)))
        .map_or("unk", |(_, v)| *v)
}

fn normalize_system_event_kind(raw: &str) -> &'static str {
    match raw.trim().to_ascii_uppercase().as_str() {
        "CREATED" => "created",
        "UPDATED" => "updated",
        "MEMBER_ADDED" => "member_added",
        "MEMBER_REMOVED" => "member_removed",
        "ROLE_CHANGED" => "role_changed",
        _ => "other",
    }
}

fn find_json_field_value<'a>(haystack: &'a str, key: &str) -> Option<&'a str> {
    for q in ['"', '\''] {
        let pat = format!("{q}{key}{q}");
        if let Some(after) = haystack
            .find(&pat)
            .and_then(|i| haystack.get(i + pat.len()..))
            && let Some(val) = after.trim_start().strip_prefix(':')
        {
            return Some(val.trim_start());
        }
    }
    None
}

fn extract_json_str<'a>(haystack: &'a str, key: &str) -> Option<&'a str> {
    let rest = find_json_field_value(haystack, key)?;
    let q = rest.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let inner = rest.get(q.len_utf8()..)?;
    Some(inner.find(q).and_then(|e| inner.get(..e)).unwrap_or(inner))
}

fn extract_json_u64(haystack: &str, key: &str) -> Option<u64> {
    let rest = find_json_field_value(haystack, key)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<u64>().ok()
}

#[cfg(test)]
#[path = "preview_tests.rs"]
mod tests;
