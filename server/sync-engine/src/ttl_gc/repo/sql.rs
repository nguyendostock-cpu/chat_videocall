//! Isolated SQL constants for `PostgreSQL` 18 TTL partition GC & media cleanup.

/// SQL: List all currently attached child partitions of `messages`.
pub const SQL_LIST_MESSAGE_PARTITIONS: &str = "\
SELECT c.relname::TEXT \
FROM pg_inherits i \
INNER JOIN pg_class c ON c.oid = i.inhrelid \
INNER JOIN pg_class p ON p.oid = i.inhparent \
WHERE p.relname = 'messages' \
ORDER BY c.relname ASC";

/// SQL: List all currently attached child partitions of `audit_logs`.
pub const SQL_LIST_AUDIT_PARTITIONS: &str = "\
SELECT c.relname::TEXT \
FROM pg_inherits i \
INNER JOIN pg_class c ON c.oid = i.inhrelid \
INNER JOIN pg_class p ON p.oid = i.inhparent \
WHERE p.relname = 'audit_logs' \
ORDER BY c.relname ASC";

/// SQL: Delete a bounded batch of expired `message_idempotency` rows without holding long locks.
pub const SQL_DELETE_EXPIRED_IDEMPOTENCY_BATCH: &str = "\
DELETE FROM message_idempotency \
WHERE ctid IN ( \
    SELECT ctid FROM message_idempotency WHERE expires_at < $1 LIMIT $2 \
)";

/// SQL: Delete a bounded batch of expired `revoked_device_events` rows (`expires_at < cutoff`).
pub const SQL_DELETE_EXPIRED_REVOKED_DEVICES_BATCH: &str = "\
DELETE FROM revoked_device_events \
WHERE id IN ( \
    SELECT id FROM revoked_device_events WHERE expires_at < $1 LIMIT $2 \
)";

/// SQL: Delete a bounded batch of expired `password_reset_tokens` rows.
pub const SQL_DELETE_EXPIRED_PASSWORD_RESETS_BATCH: &str = "\
DELETE FROM password_reset_tokens \
WHERE id IN ( \
    SELECT id FROM password_reset_tokens WHERE expires_at < $1 LIMIT $2 \
)";

/// SQL: Delete a bounded batch of expired `message_tombstones` rows (90–180d retention).
pub const SQL_DELETE_EXPIRED_TOMBSTONES_BATCH: &str = "\
DELETE FROM message_tombstones \
WHERE id IN ( \
    SELECT id FROM message_tombstones WHERE expires_at < $1 LIMIT $2 \
)";

/// SQL: Select a bounded batch of orphan `UPLOADING` media objects older than 24h.
pub const SQL_SELECT_ORPHAN_MEDIA_BATCH: &str = "\
SELECT id, object_key, thumbnail_object_key \
FROM media_objects \
WHERE status = 'UPLOADING' AND created_at < $1 \
ORDER BY created_at ASC \
LIMIT $2";

/// SQL: Select a bounded batch of TTL-expired `MESSAGE` media objects (never `AVATAR`).
pub const SQL_SELECT_EXPIRED_MESSAGE_MEDIA_BATCH: &str = "\
SELECT id, object_key, thumbnail_object_key \
FROM media_objects \
WHERE status = 'READY' \
  AND usage_scope = 'MESSAGE' \
  AND expires_at < $1 \
ORDER BY expires_at ASC, created_at ASC \
LIMIT $2";

/// SQL: Select oldest `MESSAGE` media objects for `LocalFsStorage` Early Eviction (`> 75%` SSD).
pub const SQL_SELECT_EARLY_EVICTION_MEDIA_BATCH: &str = "\
SELECT id, object_key, thumbnail_object_key \
FROM media_objects \
WHERE status = 'READY' \
  AND usage_scope = 'MESSAGE' \
ORDER BY expires_at ASC, created_at ASC \
LIMIT $1";

/// SQL: Mark a batch of cleaned/evicted media rows as `EXPIRED`.
pub const SQL_MARK_MEDIA_EXPIRED_BATCH: &str = "\
UPDATE media_objects \
SET status = 'EXPIRED', deleted_at = $2 \
WHERE id = ANY($1::UUID[])";
