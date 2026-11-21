-- =============================================================================
-- TẦNG 1: BẢNG TRẠNG THÁI BỀN VỮNG (KHÔNG TTL — BACKUP ĐẦY ĐỦ HÀNG NGÀY)
-- Căn cứ: docs/03-system-design/database-design.md §1.4 (PostgreSQL 18.7)
-- =============================================================================

CREATE TABLE system_metadata (
    key         VARCHAR(64) PRIMARY KEY,
    value       TEXT NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO system_metadata (key, value)
VALUES ('global_timeline_epoch', '1')
ON CONFLICT (key) DO NOTHING;

CREATE TABLE users (
    id                  UUID PRIMARY KEY,
    username            VARCHAR(32) NOT NULL,
    email               VARCHAR(255) NOT NULL,
    email_verified_at   TIMESTAMPTZ,
    password_hash       TEXT NOT NULL,
    display_name        VARCHAR(64) NOT NULL,
    avatar_media_id     UUID,
    status              VARCHAR(16) NOT NULL DEFAULT 'ACTIVE',
    failed_login_count  SMALLINT NOT NULL DEFAULT 0,
    locked_until        TIMESTAMPTZ,
    deleted_at          TIMESTAMPTZ,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_users_status CHECK (status IN ('ACTIVE', 'SUSPENDED', 'DELETED')),
    CONSTRAINT chk_users_username_fmt CHECK (username ~ '^[a-zA-Z0-9._-]{3,32}$')
);

CREATE UNIQUE INDEX uq_users_username_lower ON users (LOWER(username)) WHERE status <> 'DELETED';
CREATE UNIQUE INDEX uq_users_email_lower    ON users (LOWER(email))    WHERE status <> 'DELETED';

CREATE TABLE user_devices (
    id                        UUID PRIMARY KEY,
    user_id                   UUID NOT NULL,
    device_name               VARCHAR(100) NOT NULL,
    platform                  VARCHAR(16) NOT NULL,
    app_version               VARCHAR(32) NOT NULL,
    push_token                TEXT,
    voip_push_token           TEXT,
    session_ver               INT NOT NULL DEFAULT 1,
    refresh_token_hash        BYTEA,
    refresh_token_family_id   UUID NOT NULL,
    refresh_token_expires_at  TIMESTAMPTZ,
    revoked_at                TIMESTAMPTZ,
    last_seen_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at                TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT fk_user_devices_users FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT chk_user_devices_platform CHECK (platform IN ('WINDOWS', 'MACOS', 'LINUX', 'ANDROID', 'IOS')),
    CONSTRAINT chk_user_devices_session_ver CHECK (session_ver >= 1)
);

CREATE INDEX idx_user_devices_user_active ON user_devices (user_id) WHERE revoked_at IS NULL;
CREATE UNIQUE INDEX uq_user_devices_family ON user_devices (refresh_token_family_id);

-- Lưu bền vững sự kiện thu hồi trong 15 phút để nạp lại cache moka `revoked_sessions` sau restart (ADR-004)
CREATE TABLE revoked_device_events (
    id                   BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    device_id            UUID NOT NULL,
    user_id              UUID NOT NULL,
    revoked_session_ver  INT NOT NULL,
    reason               VARCHAR(32) NOT NULL,
    revoked_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at           TIMESTAMPTZ NOT NULL,
    CONSTRAINT chk_revoked_device_events_reason CHECK (
        reason IN ('USER_REVOKED', 'PASSWORD_CHANGED', 'PASSWORD_RESET', 'TOKEN_REUSE', 'ADMIN_KICK', 'ACCOUNT_DELETED')
    )
);

CREATE INDEX idx_revoked_device_events_expires ON revoked_device_events (expires_at);
CREATE INDEX idx_revoked_device_events_device  ON revoked_device_events (device_id, revoked_session_ver);

-- Hỗ trợ ngay từ GĐ1b để an toàn khi bật ALLOW_PUBLIC_SIGNUP=true (G1-D3) & Store Compliance (US-006)
CREATE TABLE user_blocks (
    blocker_id  UUID NOT NULL,
    blocked_id  UUID NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (blocker_id, blocked_id),
    CONSTRAINT fk_user_blocks_blocker FOREIGN KEY (blocker_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT fk_user_blocks_blocked FOREIGN KEY (blocked_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT chk_user_blocks_not_self CHECK (blocker_id <> blocked_id)
);

CREATE INDEX idx_user_blocks_blocked_id ON user_blocks (blocked_id);

CREATE TABLE conversations (
    id                   UUID PRIMARY KEY,
    conv_type            VARCHAR(16) NOT NULL,
    direct_pair_key      VARCHAR(73),
    title                VARCHAR(120),
    avatar_media_id      UUID,
    head_seq_id          BIGINT NOT NULL DEFAULT 0,
    min_retained_seq_id  BIGINT NOT NULL DEFAULT 1,
    timeline_epoch       INT NOT NULL DEFAULT 1,
    last_message_at      TIMESTAMPTZ,
    created_by           UUID,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT fk_conversations_creator FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT chk_conversations_type CHECK (conv_type IN ('DIRECT', 'GROUP')),
    CONSTRAINT chk_conversations_direct_key CHECK (
        (conv_type = 'DIRECT' AND direct_pair_key IS NOT NULL) OR
        (conv_type = 'GROUP'  AND direct_pair_key IS NULL AND title IS NOT NULL)
    ),
    CONSTRAINT chk_conversations_seq_nonneg CHECK (head_seq_id >= 0 AND min_retained_seq_id >= 1 AND timeline_epoch >= 1)
);

-- Chống race condition tạo trùng 2 phòng 1-1 giữa cùng cặp user
CREATE UNIQUE INDEX uq_conversations_direct_pair ON conversations (direct_pair_key) WHERE conv_type = 'DIRECT';

CREATE TABLE conversation_members (
    conversation_id  UUID NOT NULL,
    user_id          UUID NOT NULL,
    role             VARCHAR(16) NOT NULL DEFAULT 'MEMBER',
    last_read_seq_id BIGINT NOT NULL DEFAULT 0,
    last_read_epoch  INT NOT NULL DEFAULT 1,
    muted_until      TIMESTAMPTZ,
    joined_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (conversation_id, user_id),
    CONSTRAINT fk_conversation_members_conv FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE,
    CONSTRAINT fk_conversation_members_user FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT chk_conversation_members_role CHECK (role IN ('OWNER', 'ADMIN', 'MEMBER')),
    CONSTRAINT chk_conversation_members_read_seq CHECK (last_read_seq_id >= 0 AND last_read_epoch >= 1)
);

-- Tối ưu truy vấn Batched Watermark Sync (1 query duy nhất lấy 200 phòng của user)
CREATE INDEX idx_conversation_members_user_conv ON conversation_members (user_id, conversation_id);

CREATE TABLE conversation_invites (
    id               UUID PRIMARY KEY,
    code             VARCHAR(32) NOT NULL,
    invite_type      VARCHAR(16) NOT NULL,
    conversation_id  UUID,
    created_by       UUID NOT NULL,
    max_uses         INT,
    used_count       INT NOT NULL DEFAULT 0,
    expires_at       TIMESTAMPTZ NOT NULL,
    revoked_at       TIMESTAMPTZ,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT fk_conversation_invites_conv    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE,
    CONSTRAINT fk_conversation_invites_creator FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT chk_conversation_invites_type CHECK (invite_type IN ('DIRECT_CONTACT', 'GROUP_JOIN')),
    CONSTRAINT chk_conversation_invites_uses CHECK (used_count >= 0 AND (max_uses IS NULL OR used_count <= max_uses))
);

CREATE UNIQUE INDEX uq_conversation_invites_code ON conversation_invites (code);
CREATE INDEX idx_conversation_invites_expires    ON conversation_invites (expires_at) WHERE revoked_at IS NULL;

CREATE TABLE abuse_reports (
    id               UUID PRIMARY KEY,
    reporter_id      UUID NOT NULL,
    target_user_id   UUID,
    conversation_id  UUID,
    message_id       UUID,
    reason_code      VARCHAR(32) NOT NULL,
    details          VARCHAR(1000),
    status           VARCHAR(16) NOT NULL DEFAULT 'OPEN',
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolved_at      TIMESTAMPTZ,
    CONSTRAINT fk_abuse_reports_reporter FOREIGN KEY (reporter_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT fk_abuse_reports_target   FOREIGN KEY (target_user_id) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT fk_abuse_reports_conv     FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE SET NULL,
    CONSTRAINT chk_abuse_reports_reason CHECK (reason_code IN ('SPAM', 'HARASSMENT', 'ILLEGAL_CONTENT', 'IMPERSONATION', 'OTHER')),
    CONSTRAINT chk_abuse_reports_status CHECK (status IN ('OPEN', 'REVIEWED', 'ACTIONED', 'DISMISSED'))
);

CREATE INDEX idx_abuse_reports_status_created ON abuse_reports (status, created_at DESC);

-- Lưu metadata Media trên S3/Cloudflare R2 (G1-D2) hoặc LocalFsStorage fallback
-- Quy ước prefix S3/R2: `msg/YYYY-MM-DD/<id>` (áp Lifecycle 14 ngày) vs `avatar/<owner>/<id>` (không áp TTL 14 ngày!)
CREATE TABLE media_objects (
    id                    UUID PRIMARY KEY,
    usage_scope           VARCHAR(16) NOT NULL DEFAULT 'MESSAGE',
    conversation_id       UUID,
    uploader_id           UUID NOT NULL,
    storage_backend       VARCHAR(16) NOT NULL,
    object_key            VARCHAR(512) NOT NULL,
    thumbnail_object_key  VARCHAR(512),
    file_name             VARCHAR(255) NOT NULL,
    declared_size_bytes   BIGINT NOT NULL,
    actual_size_bytes     BIGINT,
    detected_mime         VARCHAR(127),
    sha256_hex            CHAR(64),
    media_kind            VARCHAR(16) NOT NULL,
    width                 INT,
    height                INT,
    status                VARCHAR(16) NOT NULL DEFAULT 'UPLOADING',
    expires_at            TIMESTAMPTZ,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at          TIMESTAMPTZ,
    deleted_at            TIMESTAMPTZ,
    CONSTRAINT fk_media_objects_conv     FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE,
    CONSTRAINT fk_media_objects_uploader FOREIGN KEY (uploader_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT chk_media_objects_scope   CHECK (usage_scope IN ('MESSAGE', 'AVATAR')),
    CONSTRAINT chk_media_objects_scope_rules CHECK (
        (usage_scope = 'MESSAGE' AND conversation_id IS NOT NULL AND expires_at IS NOT NULL) OR
        (usage_scope = 'AVATAR'  AND media_kind = 'IMAGE' AND declared_size_bytes <= 5242880 AND expires_at IS NULL)
    ),
    CONSTRAINT chk_media_objects_backend CHECK (storage_backend IN ('S3_R2', 'LOCAL_FS')),
    CONSTRAINT chk_media_objects_kind    CHECK (media_kind IN ('IMAGE', 'VIDEO', 'AUDIO', 'FILE')),
    CONSTRAINT chk_media_objects_status  CHECK (status IN ('UPLOADING', 'READY', 'EXPIRED', 'REVOKED')),
    CONSTRAINT chk_media_objects_size    CHECK (
        declared_size_bytes > 0 AND declared_size_bytes <= 26214400 AND
        (actual_size_bytes IS NULL OR (actual_size_bytes > 0 AND actual_size_bytes <= 26214400))
    ),
    CONSTRAINT chk_media_objects_dims    CHECK (
        (width  IS NULL OR (width  > 0 AND width  <= 8192)) AND
        (height IS NULL OR (height > 0 AND height <= 8192))
    )
);

CREATE UNIQUE INDEX uq_media_objects_object_key ON media_objects (object_key);
CREATE INDEX idx_media_objects_gc_uploading ON media_objects (created_at) WHERE status = 'UPLOADING';
CREATE INDEX idx_media_objects_gc_ready_exp ON media_objects (expires_at, created_at) WHERE status = 'READY' AND usage_scope = 'MESSAGE';

-- Hạn mức tải lên theo ngày UTC (<= 100 MiB/ngày/user = 104,857,600 bytes) chống race condition
CREATE TABLE user_media_quotas (
    user_id     UUID NOT NULL,
    quota_date  DATE NOT NULL,
    used_bytes  BIGINT NOT NULL DEFAULT 0,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, quota_date),
    CONSTRAINT fk_user_media_quotas_user FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT chk_user_media_quotas_nonneg CHECK (used_bytes >= 0)
);

CREATE INDEX idx_user_media_quotas_date ON user_media_quotas (quota_date);

CREATE TABLE password_reset_tokens (
    id          UUID PRIMARY KEY,
    user_id     UUID NOT NULL,
    token_hash  BYTEA NOT NULL,
    issued_via  VARCHAR(16) NOT NULL,
    expires_at  TIMESTAMPTZ NOT NULL,
    used_at     TIMESTAMPTZ,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT fk_password_reset_tokens_user FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT chk_password_reset_tokens_via CHECK (issued_via IN ('EMAIL', 'ADMIN_CLI'))
);

CREATE UNIQUE INDEX uq_password_reset_tokens_hash ON password_reset_tokens (token_hash);
CREATE INDEX idx_password_reset_tokens_expires    ON password_reset_tokens (expires_at) WHERE used_at IS NULL;
