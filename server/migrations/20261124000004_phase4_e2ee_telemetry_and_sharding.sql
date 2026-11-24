-- =============================================================================
-- GIAI ĐOẠN 4 MIGRATION: E2EE, ZERO-PII TELEMETRY, MULTI-REGION MEDIA & SHARDING
-- Tệp: server/migrations/20261124000004_phase4_e2ee_telemetry_and_sharding.sql
-- Chuẩn: Expand-and-Contract Zero-Rewrite (PG18.7, 100% tương thích ngược GĐ1-GĐ3)
-- Căn cứ: docs/03-system-design/database-design.md §1.7
-- =============================================================================

-- -----------------------------------------------------------------------------
-- 1. EXPAND-AND-CONTRACT ZERO-REWRITE TRÊN BẢNG HIỆN HỮU (`conversations`, `messages`)
-- -----------------------------------------------------------------------------
-- PostgreSQL 11+: ADD COLUMN NULLABLE hoặc DEFAULT hằng số chỉ cập nhật catalog (< 5 ms, 0 table rewrite)
ALTER TABLE conversations
    ADD COLUMN IF NOT EXISTS shard_id SMALLINT NOT NULL DEFAULT 0;

ALTER TABLE conversations
    ADD CONSTRAINT chk_conversations_shard_nonneg
    CHECK (shard_id >= 0) NOT VALID;
ALTER TABLE conversations
    VALIDATE CONSTRAINT chk_conversations_shard_nonneg;

ALTER TABLE messages
    ADD COLUMN IF NOT EXISTS e2ee_ciphertext BYTEA;

ALTER TABLE messages
    ADD CONSTRAINT chk_messages_e2ee_len
    CHECK (e2ee_ciphertext IS NULL OR OCTET_LENGTH(e2ee_ciphertext) <= 32768) NOT VALID;
ALTER TABLE messages
    VALIDATE CONSTRAINT chk_messages_e2ee_len;

-- -----------------------------------------------------------------------------
-- 2. TẦNG 1 BỀN VỮNG: LƯU TRỮ KHÓA CÔNG KHAI & PHÂN PHỐI E2EE (US-033, 0% KHÓA RIÊNG)
-- -----------------------------------------------------------------------------
CREATE TABLE e2ee_identity_keys (
    user_id            UUID NOT NULL,
    device_id          UUID NOT NULL,
    registration_id    INT NOT NULL,
    identity_sign_pub  BYTEA NOT NULL, -- 32-byte Ed25519 public key (xác minh chữ ký SPK)
    identity_dh_pub    BYTEA NOT NULL, -- 32-byte X25519 public key (thỏa thuận khóa X3DH)
    key_version        INT NOT NULL DEFAULT 1,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, device_id),
    CONSTRAINT fk_e2ee_identity_keys_user   FOREIGN KEY (user_id)   REFERENCES users (id)        ON DELETE CASCADE,
    CONSTRAINT fk_e2ee_identity_keys_device FOREIGN KEY (device_id) REFERENCES user_devices (id) ON DELETE CASCADE,
    CONSTRAINT chk_e2ee_identity_key_lens CHECK (
        OCTET_LENGTH(identity_sign_pub) = 32 AND
        OCTET_LENGTH(identity_dh_pub)   = 32 AND
        registration_id > 0 AND
        key_version >= 1
    )
);

CREATE TABLE e2ee_signed_prekeys (
    user_id     UUID NOT NULL,
    device_id   UUID NOT NULL,
    key_id      INT NOT NULL,
    public_key  BYTEA NOT NULL, -- 32-byte X25519 public key
    signature   BYTEA NOT NULL, -- 64-byte Ed25519 signature bởi identity_sign_pub
    is_active   BOOLEAN NOT NULL DEFAULT TRUE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at  TIMESTAMPTZ,
    PRIMARY KEY (user_id, device_id, key_id),
    CONSTRAINT fk_e2ee_signed_prekeys_identity
        FOREIGN KEY (user_id, device_id) REFERENCES e2ee_identity_keys (user_id, device_id) ON DELETE CASCADE,
    CONSTRAINT chk_e2ee_signed_prekeys_lens CHECK (
        key_id >= 0 AND
        OCTET_LENGTH(public_key) = 32 AND
        OCTET_LENGTH(signature)  = 64
    )
);

-- Bảo đảm mỗi thiết bị chỉ có đúng 1 Signed PreKey đang hoạt động tại một thời điểm
CREATE UNIQUE INDEX uq_e2ee_signed_prekeys_active
    ON e2ee_signed_prekeys (user_id, device_id)
    WHERE is_active = TRUE;

CREATE TABLE e2ee_one_time_prekeys (
    user_id             UUID NOT NULL,
    device_id           UUID NOT NULL,
    key_id              INT NOT NULL,
    public_key          BYTEA NOT NULL, -- 32-byte X25519 public key
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    claimed_at          TIMESTAMPTZ,
    claimed_by_user_id  UUID,
    PRIMARY KEY (user_id, device_id, key_id),
    CONSTRAINT fk_e2ee_opk_identity
        FOREIGN KEY (user_id, device_id) REFERENCES e2ee_identity_keys (user_id, device_id) ON DELETE CASCADE,
    CONSTRAINT fk_e2ee_opk_claimer
        FOREIGN KEY (claimed_by_user_id) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT chk_e2ee_opk_len CHECK (key_id >= 0 AND OCTET_LENGTH(public_key) = 32)
);

-- Tối ưu hóa cấp phát OPK nguyên tử bằng `FOR UPDATE SKIP LOCKED LIMIT 1`
CREATE INDEX idx_e2ee_opk_unclaimed
    ON e2ee_one_time_prekeys (user_id, device_id, key_id ASC)
    WHERE claimed_at IS NULL;

CREATE INDEX idx_e2ee_opk_claimed_gc
    ON e2ee_one_time_prekeys (claimed_at)
    WHERE claimed_at IS NOT NULL;

CREATE TABLE conversation_e2ee_state (
    conversation_id       UUID PRIMARY KEY,
    e2ee_enabled          BOOLEAN NOT NULL DEFAULT FALSE,
    cipher_suite          VARCHAR(32) NOT NULL DEFAULT 'X3DH_DR_CHACHA20_V1',
    sframe_enabled        BOOLEAN NOT NULL DEFAULT FALSE,
    current_sframe_epoch  INT NOT NULL DEFAULT 1,
    enabled_by_user_id    UUID,
    enabled_at            TIMESTAMPTZ,
    updated_at            TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT fk_conv_e2ee_state_conv FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE,
    CONSTRAINT fk_conv_e2ee_state_user FOREIGN KEY (enabled_by_user_id) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT chk_conv_e2ee_cipher_suite CHECK (
        cipher_suite IN ('X3DH_DR_CHACHA20_V1', 'SENDER_KEY_CHACHA20_V1')
    ),
    CONSTRAINT chk_conv_e2ee_sframe_epoch CHECK (current_sframe_epoch >= 1)
);

CREATE TABLE e2ee_sender_key_distributions (
    id                   BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    conversation_id      UUID NOT NULL,
    sender_user_id       UUID NOT NULL,
    sender_device_id     UUID NOT NULL,
    recipient_user_id    UUID NOT NULL,
    recipient_device_id  UUID NOT NULL,
    key_generation       INT NOT NULL,
    sframe_epoch         INT NOT NULL DEFAULT 1,
    encrypted_payload    BYTEA NOT NULL, -- Bản mã SenderKeyDistributionMessage (<= 4 KiB)
    created_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    delivered_at         TIMESTAMPTZ,
    expires_at           TIMESTAMPTZ NOT NULL,
    CONSTRAINT fk_e2ee_skd_conv      FOREIGN KEY (conversation_id)     REFERENCES conversations (id) ON DELETE CASCADE,
    CONSTRAINT fk_e2ee_skd_sender    FOREIGN KEY (sender_user_id)      REFERENCES users (id)         ON DELETE CASCADE,
    CONSTRAINT fk_e2ee_skd_sdev      FOREIGN KEY (sender_device_id)    REFERENCES user_devices (id)  ON DELETE CASCADE,
    CONSTRAINT fk_e2ee_skd_recip     FOREIGN KEY (recipient_user_id)   REFERENCES users (id)         ON DELETE CASCADE,
    CONSTRAINT fk_e2ee_skd_rdev      FOREIGN KEY (recipient_device_id) REFERENCES user_devices (id)  ON DELETE CASCADE,
    CONSTRAINT uq_e2ee_skd_pair_gen  UNIQUE (conversation_id, sender_device_id, recipient_device_id, key_generation),
    CONSTRAINT chk_e2ee_skd_payload  CHECK (
        OCTET_LENGTH(encrypted_payload) > 0 AND
        OCTET_LENGTH(encrypted_payload) <= 4096 AND
        key_generation >= 1 AND
        sframe_epoch   >= 1
    )
);

CREATE INDEX idx_e2ee_skd_recipient_pending
    ON e2ee_sender_key_distributions (conversation_id, recipient_user_id, recipient_device_id, id ASC);
CREATE INDEX idx_e2ee_skd_expires
    ON e2ee_sender_key_distributions (expires_at);

-- -----------------------------------------------------------------------------
-- 3. TẦNG 2 PHÂN VÙNG THÁNG: TELEMETRY CLIENT ZERO-PII (US-043 — 0 CỘT PII / ID THÔ!)
-- -----------------------------------------------------------------------------
-- CẤM TUYỆT ĐỐI thêm cột `user_id`, `device_id`, `conversation_id`, `actor_ip`, `email` vào bảng này!
CREATE TABLE telemetry_client_events (
    id                    BIGINT GENERATED ALWAYS AS IDENTITY,
    recorded_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    event_kind            VARCHAR(32) NOT NULL,
    platform              VARCHAR(16) NOT NULL,
    app_version           VARCHAR(32) NOT NULL,
    region_hint           VARCHAR(32) NOT NULL DEFAULT 'auto',
    transport_mode        VARCHAR(24) NOT NULL DEFAULT 'WSS_ONLY',
    sample_rate_bps       INT NOT NULL DEFAULT 10000,
    crash_free            BOOLEAN,
    cold_start_ms         INT,
    sqlite_busy_count     INT,
    wal_size_bytes        BIGINT,
    fts_p95_ms            INT,
    quic_fallback_ms      INT,
    smart_heartbeat_secs  INT,
    PRIMARY KEY (id, recorded_at),
    CONSTRAINT chk_telemetry_event_kind CHECK (
        event_kind IN (
            'APP_SESSION_SUMMARY', 'COLD_START', 'SQLITE_HEALTH',
            'TRANSPORT_FALLBACK', 'STORAGE_EVICTION', 'E2EE_DESYNC_RECOVERY'
        )
    ),
    CONSTRAINT chk_telemetry_platform CHECK (
        platform IN ('WINDOWS', 'MACOS', 'LINUX', 'ANDROID', 'IOS')
    ),
    CONSTRAINT chk_telemetry_transport CHECK (
        transport_mode IN ('QUIC', 'WSS_FALLBACK', 'WSS_ONLY')
    ),
    CONSTRAINT chk_telemetry_bounds CHECK (
        sample_rate_bps BETWEEN 1 AND 10000 AND
        (cold_start_ms        IS NULL OR cold_start_ms        >= 0) AND
        (sqlite_busy_count    IS NULL OR sqlite_busy_count    >= 0) AND
        (wal_size_bytes       IS NULL OR wal_size_bytes       >= 0) AND
        (fts_p95_ms           IS NULL OR fts_p95_ms           >= 0) AND
        (quic_fallback_ms     IS NULL OR quic_fallback_ms     >= 0) AND
        (smart_heartbeat_secs IS NULL OR smart_heartbeat_secs BETWEEN 15 AND 600)
    )
) PARTITION BY RANGE (recorded_at);

CREATE INDEX idx_telemetry_events_kind_time
    ON telemetry_client_events (event_kind, recorded_at DESC);
CREATE INDEX idx_telemetry_events_platform_ver
    ON telemetry_client_events (platform, app_version, recorded_at DESC);

-- Khởi tạo sẵn phân vùng tháng hiện tại + 2 tháng kế tiếp (UTC); TTL GC dọn sau 90 ngày bằng DETACH CONCURRENTLY + DROP
DO $$
DECLARE
    base_month TIMESTAMPTZ := date_trunc('month', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC';
    m_start    TIMESTAMPTZ;
    m_end      TIMESTAMPTZ;
    part_name  TEXT;
    offset_m   INT;
BEGIN
    FOR offset_m IN 0..2 LOOP
        m_start := base_month + make_interval(months => offset_m);
        m_end := base_month + make_interval(months => offset_m + 1);
        part_name := 'telemetry_client_events_' || to_char(m_start AT TIME ZONE 'UTC', 'YYYY_MM');
        EXECUTE format(
            'CREATE TABLE IF NOT EXISTS %I PARTITION OF telemetry_client_events FOR VALUES FROM (%L) TO (%L)',
            part_name,
            m_start,
            m_end
        );
    END LOOP;
END $$;

-- -----------------------------------------------------------------------------
-- 4. TẦNG 1 ĐA VÙNG & PHÂN MẢNH: `media_region_endpoints` & `cluster_shard_map` (US-044)
-- -----------------------------------------------------------------------------
CREATE TABLE media_region_endpoints (
    region_code             VARCHAR(32) PRIMARY KEY,
    display_name            VARCHAR(64) NOT NULL,
    sfu_signaling_endpoint  VARCHAR(255) NOT NULL,
    turn_urls_json          JSONB NOT NULL DEFAULT '[]'::JSONB,
    priority_weight         SMALLINT NOT NULL DEFAULT 100,
    health_status           VARCHAR(16) NOT NULL DEFAULT 'HEALTHY',
    cpu_core_pct            SMALLINT NOT NULL DEFAULT 0,
    active_rooms            INT NOT NULL DEFAULT 0,
    last_heartbeat_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_media_regions_code   CHECK (region_code ~ '^[a-z0-9-]{2,32}$'),
    CONSTRAINT chk_media_regions_health CHECK (health_status IN ('HEALTHY', 'DEGRADED', 'UNHEALTHY', 'DRAINING')),
    CONSTRAINT chk_media_regions_cpu    CHECK (cpu_core_pct BETWEEN 0 AND 100),
    CONSTRAINT chk_media_regions_prio   CHECK (priority_weight > 0 AND active_rooms >= 0)
);

CREATE INDEX idx_media_regions_health_prio
    ON media_region_endpoints (health_status, priority_weight ASC, cpu_core_pct ASC);

CREATE TABLE cluster_shard_map (
    shard_id          SMALLINT PRIMARY KEY,
    hash_range_start  INT NOT NULL,
    hash_range_end    INT NOT NULL,
    primary_dsn_key   VARCHAR(64) NOT NULL,
    replica_dsn_keys  JSONB NOT NULL DEFAULT '[]'::JSONB,
    status            VARCHAR(16) NOT NULL DEFAULT 'ACTIVE',
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_cluster_shard_id     CHECK (shard_id >= 0),
    CONSTRAINT chk_cluster_shard_range  CHECK (hash_range_start >= 0 AND hash_range_end >= hash_range_start AND hash_range_end <= 65535),
    CONSTRAINT chk_cluster_shard_status CHECK (status IN ('ACTIVE', 'MIGRATING', 'READ_ONLY'))
);

-- Seed shard mặc định 0 phủ toàn dải 0..=65535 (tương thích 100% triển khai single-node & sẵn sàng split-shard GĐ4)
INSERT INTO cluster_shard_map (shard_id, hash_range_start, hash_range_end, primary_dsn_key, replica_dsn_keys, status)
VALUES (0, 0, 65535, 'primary', '[]'::JSONB, 'ACTIVE')
ON CONFLICT (shard_id) DO NOTHING;
