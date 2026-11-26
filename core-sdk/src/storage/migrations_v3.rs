//! Client `SQLite` Schema `v3` DDL (`PRAGMA user_version = 3`, Sub-Wave 5.1B).
//!
//! Atomically rebuilds `media_cache` (`WITHOUT ROWID`) inside `run_migrations`'s
//! `BEGIN IMMEDIATE` transaction (12-step table rebuild, `BLK-W51-01` / `LOW-W51-R2-01`) so that:
//! - `conversation_id` becomes nullable (valid for `AVATAR` or pre-sync downloads under
//!   `PRAGMA foreign_keys = ON`),
//! - 7 storage/TTL/integrity metadata columns are added (`media_kind`, `usage_scope`,
//!   `origin_kind`, `expires_at_ms`, `sha256_hex`, `is_encrypted`, `pinned`),
//! - `idx_media_cache_lru` is recreated identically.

/// Sub-Wave 5.1B forward-only `SQLite` DDL (`user_version = 2 -> 3`).
pub(super) const MIGRATION_V3_SQL: &str = r"
CREATE TABLE media_cache_v3 (
    media_id             TEXT PRIMARY KEY NOT NULL,
    conversation_id      TEXT,
    file_name            TEXT NOT NULL,
    mime_type            TEXT NOT NULL,
    size_bytes           INTEGER NOT NULL,
    width                INTEGER,
    height               INTEGER,
    local_path           TEXT,
    thumbnail_path       TEXT,
    download_status      TEXT NOT NULL DEFAULT 'NOT_DOWNLOADED'
        CHECK (download_status IN ('NOT_DOWNLOADED', 'DOWNLOADING', 'READY', 'EXPIRED')),
    last_accessed_at_ms  INTEGER NOT NULL,
    media_kind           TEXT NOT NULL DEFAULT 'FILE',
    usage_scope          TEXT NOT NULL DEFAULT 'MESSAGE',
    origin_kind          TEXT NOT NULL DEFAULT 'DOWNLOADED',
    expires_at_ms        INTEGER,
    sha256_hex           TEXT,
    is_encrypted         INTEGER NOT NULL DEFAULT 0 CHECK (is_encrypted IN (0, 1)),
    pinned               INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
) WITHOUT ROWID;

INSERT INTO media_cache_v3 (
    media_id, conversation_id, file_name, mime_type, size_bytes,
    width, height, local_path, thumbnail_path, download_status,
    last_accessed_at_ms
)
SELECT
    media_id,
    CASE
        WHEN EXISTS (SELECT 1 FROM conversations c WHERE c.id = media_cache.conversation_id)
        THEN media_cache.conversation_id
        ELSE NULL
    END,
    file_name,
    mime_type,
    size_bytes,
    width,
    height,
    local_path,
    thumbnail_path,
    download_status,
    last_accessed_at_ms
FROM media_cache;

DROP TABLE media_cache;

ALTER TABLE media_cache_v3 RENAME TO media_cache;

CREATE INDEX IF NOT EXISTS idx_media_cache_lru
    ON media_cache (last_accessed_at_ms ASC)
    WHERE download_status = 'READY';
";
