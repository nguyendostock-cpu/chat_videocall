//! `SQLite` imperative shell for 3-tier conversation preview candidate selection, transactional
//! preview recomputation, and idempotent cold-start legacy orphan self-healing (`Sub-Wave 5.1A`).

use rusqlite::{Connection, OptionalExtension as _, Transaction, TransactionBehavior, params};
use serde_json::Value;

use crate::storage::StorageError;
use crate::storage::preview::{
    CALL_MEDIA_TABLE, CALL_OUTCOME_TABLE, PREVIEW_SENTINEL, PreviewInput, encode_message_preview,
    extract_system_event_target_user_id, json_str, looks_like_raw_uuid, match_call_token,
    media_metadata_needs_cache_fallback, parse_json_object,
};

/// `local_meta` key gating the one-shot legacy preview self-heal (`0` `SQLite` schema bump in 5.1A).
pub const KEY_PREVIEW_FORMAT_VERSION: &str = "preview_format_version";
/// Current structured preview format version persisted into `local_meta`.
pub const CURRENT_PREVIEW_FORMAT_VERSION: &str = "1";

const META_KEY_CURRENT_USER_ID: &str = "current_user_id";

const SQL_SELECT_TIER_A_PENDING: &str = "SELECT msg_type, body_text, metadata_json, sender_id, media_id, send_status, revoked_at_ms, created_at_ms, local_rowid FROM messages WHERE conversation_id = ?1 AND seq_id IS NULL AND send_status NOT IN ('FAILED_NO_PERMISSION', 'FAILED_PAYLOAD_TOO_LARGE') ORDER BY created_at_ms DESC, local_rowid DESC LIMIT 1";
const SQL_SELECT_TIER_B_COMMITTED: &str = "SELECT msg_type, body_text, metadata_json, sender_id, media_id, send_status, revoked_at_ms, created_at_ms, local_rowid FROM messages WHERE conversation_id = ?1 AND seq_id IS NOT NULL AND msg_type NOT IN ('SYSTEM_SYNC_GAP', 'SYSTEM_EPOCH_RESET') ORDER BY timeline_epoch DESC, seq_id DESC, seq_sub_order DESC, local_rowid DESC LIMIT 1";
const SQL_SELECT_TIER_C_MARKER: &str = "SELECT msg_type, body_text, metadata_json, sender_id, media_id, send_status, revoked_at_ms, created_at_ms, local_rowid FROM messages WHERE conversation_id = ?1 AND seq_id IS NOT NULL AND msg_type IN ('SYSTEM_SYNC_GAP', 'SYSTEM_EPOCH_RESET') ORDER BY timeline_epoch DESC, seq_id DESC, seq_sub_order DESC, local_rowid DESC LIMIT 1";

const SQL_LOOKUP_MEDIA_CACHE: &str =
    "SELECT mime_type, file_name FROM media_cache WHERE media_id = ?1";
const SQL_LOOKUP_USER_DISPLAY_NAME: &str = "SELECT display_name FROM users_cache WHERE id = ?1";
const SQL_SELECT_ALL_CONV_PREVIEWS: &str =
    "SELECT id, last_message_preview FROM conversations ORDER BY id ASC";
const SQL_UPDATE_CONV_PREVIEW_AND_TS: &str = "UPDATE conversations SET last_message_preview = ?1, last_message_at_ms = CASE WHEN last_message_at_ms IS NULL OR ?2 > last_message_at_ms THEN ?2 ELSE last_message_at_ms END WHERE id = ?3";
const SQL_UPDATE_CONV_PREVIEW_ONLY: &str =
    "UPDATE conversations SET last_message_preview = ?1 WHERE id = ?2";
const SQL_GET_LOCAL_META: &str = "SELECT value FROM local_meta WHERE key = ?1";
const SQL_SET_LOCAL_META: &str = "INSERT INTO local_meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value";

/// Latest previewable message candidate hydrated with lightweight cache context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewCandidateRow {
    pub msg_type: String,
    pub body_text: Option<String>,
    pub metadata_json: String,
    pub sender_id: String,
    pub media_id: Option<String>,
    pub send_status: String,
    pub revoked_at_ms: Option<i64>,
    pub created_at_ms: i64,
    pub local_rowid: i64,
    pub media_mime_fallback: Option<String>,
    pub media_file_name_fallback: Option<String>,
    pub target_display_name: Option<String>,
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

/// Encodes a hydrated [`PreviewCandidateRow`] via the pure preview encoder.
#[must_use]
pub fn encode_candidate_preview(
    candidate: &PreviewCandidateRow,
    current_user_id: Option<&str>,
) -> Option<String> {
    encode_message_preview(&PreviewInput {
        msg_type: &candidate.msg_type,
        body_text: candidate.body_text.as_deref(),
        metadata_json: Some(&candidate.metadata_json),
        sender_id: Some(&candidate.sender_id),
        current_user_id,
        revoked: candidate.revoked_at_ms.is_some(),
        media_mime_fallback: candidate.media_mime_fallback.as_deref(),
        media_file_name_fallback: candidate.media_file_name_fallback.as_deref(),
        target_display_name: candidate.target_display_name.as_deref(),
    })
}

/// Selects the latest preview candidate using 3-tier arbitration (`HRK-W51-01`, `MED-W51A-02`).
pub fn select_latest_preview_candidate(
    conn: &Connection,
    conversation_id: &str,
) -> Result<Option<PreviewCandidateRow>, StorageError> {
    let cand_a = query_candidate(conn, SQL_SELECT_TIER_A_PENDING, conversation_id)?;
    let cand_b = query_candidate(conn, SQL_SELECT_TIER_B_COMMITTED, conversation_id)?;
    let chosen = match (cand_a, cand_b) {
        (Some(a), Some(b))
            if (a.created_at_ms, a.local_rowid) >= (b.created_at_ms, b.local_rowid) =>
        {
            Some(a)
        }
        (_, Some(b)) => Some(b),
        (Some(a), None) => Some(a),
        (None, None) => query_candidate(conn, SQL_SELECT_TIER_C_MARKER, conversation_id)?,
    };
    let Some(mut row) = chosen else {
        return Ok(None);
    };
    enrich_candidate_context(conn, &mut row)?;
    Ok(Some(row))
}

/// Recomputes `conversations.last_message_preview` for one room inside `tx` (`None` if empty).
pub fn recompute_conversation_preview_in_tx(
    tx: &Transaction<'_>,
    conversation_id: &str,
    current_user_id: Option<&str>,
) -> Result<Option<String>, StorageError> {
    if let Some(cand) = select_latest_preview_candidate(tx, conversation_id)? {
        let preview = encode_candidate_preview(&cand, current_user_id);
        tx.execute(
            SQL_UPDATE_CONV_PREVIEW_AND_TS,
            params![preview, cand.created_at_ms, conversation_id],
        )?;
        Ok(preview)
    } else {
        tx.execute(
            SQL_UPDATE_CONV_PREVIEW_ONLY,
            params![Option::<String>::None, conversation_id],
        )?;
        Ok(None)
    }
}

/// Recomputes `last_message_preview` for all rooms inside `tx`, safely healing orphan legacy values.
pub fn recompute_all_conversation_previews_in_tx(
    tx: &Transaction<'_>,
    current_user_id: Option<&str>,
) -> Result<usize, StorageError> {
    let mut updated = 0_usize;
    for (conv_id, existing_preview) in load_all_conversation_previews(tx)? {
        if let Some(cand) = select_latest_preview_candidate(tx, &conv_id)? {
            let next = encode_candidate_preview(&cand, current_user_id);
            if next != existing_preview {
                tx.execute(
                    SQL_UPDATE_CONV_PREVIEW_AND_TS,
                    params![next, cand.created_at_ms, conv_id],
                )?;
                updated = updated.saturating_add(1);
            }
        } else if let Some(ref raw) = existing_preview
            && let Some(healed) = heal_orphan_legacy_preview(raw)
        {
            tx.execute(SQL_UPDATE_CONV_PREVIEW_ONLY, params![healed, conv_id])?;
            updated = updated.saturating_add(1);
        }
    }
    Ok(updated)
}

/// Runs the one-shot idempotent cold-start legacy preview self-heal (`local_meta['preview_format_version']`).
pub fn heal_legacy_previews_if_needed(
    conn: &mut Connection,
    current_user_id: Option<&str>,
) -> Result<usize, StorageError> {
    if is_preview_format_current(conn)? {
        return Ok(0);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if is_preview_format_current(&tx)? {
        return Ok(0);
    }
    let updated = recompute_all_conversation_previews_in_tx(&tx, current_user_id)?;
    tx.execute(
        SQL_SET_LOCAL_META,
        params![KEY_PREVIEW_FORMAT_VERSION, CURRENT_PREVIEW_FORMAT_VERSION],
    )?;
    tx.commit()?;
    Ok(updated)
}

/// Reads `local_meta['current_user_id']` inside an active transaction, ignoring blank values.
pub fn read_current_user_id_in_tx(tx: &Transaction<'_>) -> Result<Option<String>, StorageError> {
    let raw = read_local_meta_conn(tx, META_KEY_CURRENT_USER_ID)?;
    Ok(raw.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()))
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

fn is_preview_format_current(conn: &Connection) -> Result<bool, StorageError> {
    Ok(
        read_local_meta_conn(conn, KEY_PREVIEW_FORMAT_VERSION)?.as_deref()
            == Some(CURRENT_PREVIEW_FORMAT_VERSION),
    )
}

fn query_candidate(
    conn: &Connection,
    sql: &str,
    conversation_id: &str,
) -> Result<Option<PreviewCandidateRow>, StorageError> {
    let mut stmt = conn.prepare_cached(sql)?;
    let row = stmt
        .query_row(params![conversation_id], |r| {
            Ok(PreviewCandidateRow {
                msg_type: r.get(0)?,
                body_text: r.get(1)?,
                metadata_json: r.get(2)?,
                sender_id: r.get(3)?,
                media_id: r.get(4)?,
                send_status: r.get(5)?,
                revoked_at_ms: r.get(6)?,
                created_at_ms: r.get(7)?,
                local_rowid: r.get(8)?,
                media_mime_fallback: None,
                media_file_name_fallback: None,
                target_display_name: None,
            })
        })
        .optional()?;
    Ok(row)
}

fn enrich_candidate_context(
    conn: &Connection,
    row: &mut PreviewCandidateRow,
) -> Result<(), StorageError> {
    if row.msg_type == "MEDIA"
        && media_metadata_needs_cache_fallback(&row.metadata_json)
        && let Some(ref media_id) = row.media_id
        && let Some((mime, name)) = conn
            .prepare_cached(SQL_LOOKUP_MEDIA_CACHE)?
            .query_row(params![media_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?
    {
        row.media_mime_fallback = Some(mime);
        row.media_file_name_fallback = Some(name);
    }
    if row.msg_type == "SYSTEM_GROUP"
        && let Some(target_uid) = extract_system_event_target_user_id(&row.metadata_json)
        && let Some(display_name) = conn
            .prepare_cached(SQL_LOOKUP_USER_DISPLAY_NAME)?
            .query_row(params![target_uid], |r| r.get::<_, String>(0))
            .optional()?
    {
        let trimmed = display_name.trim();
        if !trimmed.is_empty() && !looks_like_raw_uuid(trimmed) {
            row.target_display_name = Some(trimmed.to_owned());
        }
    }
    Ok(())
}

fn load_all_conversation_previews(
    tx: &Transaction<'_>,
) -> Result<Vec<(String, Option<String>)>, StorageError> {
    let mut stmt = tx.prepare_cached(SQL_SELECT_ALL_CONV_PREVIEWS)?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
    })?;
    let mut out = Vec::new();
    for item in rows {
        out.push(item?);
    }
    Ok(out)
}

fn read_local_meta_conn(conn: &Connection, key: &str) -> Result<Option<String>, StorageError> {
    let mut stmt = conn.prepare_cached(SQL_GET_LOCAL_META)?;
    Ok(stmt
        .query_row(params![key], |r| r.get::<_, String>(0))
        .optional()?)
}
