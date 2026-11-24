//! Client `SQLite` Schema `v2` DDL (`PRAGMA user_version = 2`, `database-design.md` §2.5).
//!
//! Adds non-destructive E2EE columns on `conversations` & `messages` plus the 5 Phase 4 tables:
//! `e2ee_sessions`, `e2ee_peer_identities`, `e2ee_sender_keys`, `network_heartbeat_profiles`,
//! and `backup_transfer_state`.

/// Phase 4 forward-only `SQLite` DDL (`user_version = 1 -> 2`), matching `database-design.md` §2.5.
pub(super) const MIGRATION_V2_SQL: &str = r"
ALTER TABLE conversations
    ADD COLUMN e2ee_enabled INTEGER NOT NULL DEFAULT 0 CHECK (e2ee_enabled IN (0, 1));
ALTER TABLE conversations
    ADD COLUMN sframe_epoch INTEGER NOT NULL DEFAULT 1 CHECK (sframe_epoch >= 1);

ALTER TABLE messages
    ADD COLUMN is_e2ee INTEGER NOT NULL DEFAULT 0 CHECK (is_e2ee IN (0, 1));
ALTER TABLE messages
    ADD COLUMN e2ee_state TEXT NOT NULL DEFAULT 'PLAINTEXT'
        CHECK (e2ee_state IN ('PLAINTEXT', 'DECRYPTED', 'DECRYPTION_DESYNC', 'PENDING_KEY'));

CREATE TABLE IF NOT EXISTS e2ee_sessions (
    peer_user_id           TEXT NOT NULL,
    peer_device_id         TEXT NOT NULL,
    session_id             TEXT NOT NULL,
    root_key_blob          BLOB NOT NULL,
    send_chain_key_blob    BLOB,
    recv_chain_key_blob    BLOB,
    send_ratchet_priv_blob BLOB,
    recv_ratchet_pub_blob  BLOB,
    send_msg_num           INTEGER NOT NULL DEFAULT 0 CHECK (send_msg_num >= 0),
    recv_msg_num           INTEGER NOT NULL DEFAULT 0 CHECK (recv_msg_num >= 0),
    prev_send_chain_len    INTEGER NOT NULL DEFAULT 0 CHECK (prev_send_chain_len >= 0),
    skipped_keys_json      TEXT NOT NULL DEFAULT '{}',
    state                  TEXT NOT NULL DEFAULT 'ACTIVE'
        CHECK (state IN ('ACTIVE', 'DESYNCED', 'REKEYING')),
    updated_at_ms          INTEGER NOT NULL,
    PRIMARY KEY (peer_user_id, peer_device_id)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_e2ee_sessions_state
    ON e2ee_sessions (state, updated_at_ms DESC);

CREATE TABLE IF NOT EXISTS e2ee_peer_identities (
    peer_user_id          TEXT NOT NULL,
    peer_device_id        TEXT NOT NULL,
    identity_sign_pub     BLOB NOT NULL,
    identity_dh_pub       BLOB NOT NULL,
    identity_key_version  INTEGER NOT NULL DEFAULT 1 CHECK (identity_key_version >= 1),
    safety_number_60      TEXT NOT NULL,
    trust_status          TEXT NOT NULL DEFAULT 'TOFU'
        CHECK (trust_status IN ('TOFU', 'VERIFIED', 'KEY_CHANGED_UNACKED')),
    first_seen_at_ms      INTEGER NOT NULL,
    verified_at_ms        INTEGER,
    key_changed_at_ms     INTEGER,
    PRIMARY KEY (peer_user_id, peer_device_id)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_e2ee_peer_identities_user
    ON e2ee_peer_identities (peer_user_id, trust_status);

CREATE TABLE IF NOT EXISTS e2ee_sender_keys (
    conversation_id    TEXT NOT NULL,
    sender_user_id     TEXT NOT NULL,
    sender_device_id   TEXT NOT NULL,
    key_generation     INTEGER NOT NULL CHECK (key_generation >= 1),
    sframe_epoch       INTEGER NOT NULL DEFAULT 1 CHECK (sframe_epoch >= 1),
    chain_key_blob     BLOB NOT NULL,
    signing_pub_blob   BLOB NOT NULL,
    signing_priv_blob  BLOB,
    iteration          INTEGER NOT NULL DEFAULT 0 CHECK (iteration >= 0),
    is_own_key         INTEGER NOT NULL DEFAULT 0 CHECK (is_own_key IN (0, 1)),
    updated_at_ms      INTEGER NOT NULL,
    PRIMARY KEY (conversation_id, sender_user_id, sender_device_id, key_generation),
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS network_heartbeat_profiles (
    network_fingerprint_hash  TEXT PRIMARY KEY NOT NULL,
    transport_preference      TEXT NOT NULL DEFAULT 'QUIC'
        CHECK (transport_preference IN ('QUIC', 'WSS_FALLBACK')),
    min_interval_secs         INTEGER NOT NULL DEFAULT 30  CHECK (min_interval_secs >= 15),
    max_interval_secs         INTEGER NOT NULL DEFAULT 300 CHECK (max_interval_secs <= 600),
    current_interval_secs     INTEGER NOT NULL DEFAULT 45  CHECK (current_interval_secs BETWEEN 15 AND 600),
    consecutive_successes     INTEGER NOT NULL DEFAULT 0   CHECK (consecutive_successes >= 0),
    consecutive_failures      INTEGER NOT NULL DEFAULT 0   CHECK (consecutive_failures >= 0),
    last_probe_at_ms          INTEGER NOT NULL,
    updated_at_ms             INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS backup_transfer_state (
    session_id            TEXT PRIMARY KEY NOT NULL,
    direction             TEXT NOT NULL CHECK (direction IN ('EXPORT', 'IMPORT', 'LAN_SEND', 'LAN_RECV')),
    peer_sas_code         TEXT,
    chunk_size_bytes      INTEGER NOT NULL DEFAULT 65536 CHECK (chunk_size_bytes BETWEEN 4096 AND 1048576),
    total_chunks          INTEGER NOT NULL CHECK (total_chunks >= 0),
    completed_chunks      INTEGER NOT NULL DEFAULT 0 CHECK (completed_chunks >= 0),
    last_acked_chunk_idx  INTEGER NOT NULL DEFAULT -1 CHECK (last_acked_chunk_idx >= -1),
    total_bytes           INTEGER NOT NULL DEFAULT 0 CHECK (total_bytes >= 0),
    transferred_bytes     INTEGER NOT NULL DEFAULT 0 CHECK (transferred_bytes >= 0),
    archive_sha256_hex    TEXT,
    temp_file_path        TEXT,
    status                TEXT NOT NULL DEFAULT 'IN_PROGRESS'
        CHECK (status IN ('IN_PROGRESS', 'PAUSED', 'COMPLETED', 'FAILED', 'CANCELED')),
    started_at_ms         INTEGER NOT NULL,
    updated_at_ms         INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_backup_transfer_active
    ON backup_transfer_state (status, updated_at_ms DESC);
";
