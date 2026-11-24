# Thiết Kế Cơ Sở Dữ Liệu Server & Client (`database-design.md`)

- **Dự án**: Hệ thống Chat & Video Call Hiệu năng cao — Tiết kiệm tài nguyên đa nền tảng (5 OS)
- **Chặng**: Chặng 2–3 — Thiết Kế CSDL GĐ1–GĐ4 *(Cập nhật Wave 0A — Giai đoạn 4: PG18 Migration `000004`, SQLite `v2` & Pure-Rust Encrypting VFS)*
- **Vai trò sở hữu**: `agile-architect` (Principal Solution Architect)
- **Cập nhật lần cuối**: 2026-11-24
- **Căn cứ bắt buộc**: `A2`, `G1-D2`, `G1-D3`, `G1-D4`, `G3-P3-D2`, `ADR-002`, `ADR-004`, `ADR-007`, `ADR-009`, `ADR-010`, [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md) §2, Guardrails #2 & #3 ([gate-1-critique.md](file:///D:/Project/Idea/chat_videocall/docs/05-quality-assurance/critique-reviews/gate-1-critique.md) §5).

---

## Phần 1 — Server PostgreSQL 18.7 Schema

### 1.1. Kiến Trúc Lưu Trữ 3 Tầng (Chống Bloat & Khóa Toàn Vẹn Dữ Liệu)

Hệ thống tách tuyệt đối dữ liệu máy chủ trên PostgreSQL 18.7 thành **3 tầng vòng đời độc lập**:

| Tầng | Phạm vi Bảng | Vòng đời & Dọn rác | Sao lưu (Backup) |
| :--- | :--- | :--- | :--- |
| **Tầng 1 — Bảng Trạng thái Bền vững** | *GĐ1–GĐ3*: `users`, `user_devices`, `revoked_device_events`, `user_blocks`, `abuse_reports`, `conversations`, `conversation_members`, `conversation_invites`, `media_objects`, `user_media_quotas`, `password_reset_tokens`, `system_metadata`.<br>*GĐ4 (`000004`)*: `e2ee_identity_keys`, `e2ee_signed_prekeys`, `e2ee_one_time_prekeys`, `e2ee_sender_key_distributions`, `conversation_e2ee_state`, `media_region_endpoints`, `cluster_shard_map`. | **KHÔNG bao giờ bị TTL xóa** (trừ dọn gọn token hết hạn > 15p/24h, OPK đã tiêu thụ > 7 ngày, và bản phân phối Sender Key quá hạn 30 ngày theo lô nhỏ). | Backup AEAD (`chat-admin-cli backup-seal`, `SEC-G2-L03`) hàng ngày (`RPO ≤ 24h`, `RTO ≤ 30m` ở MVP) + **WAL archiving (`wal-archive-s3.sh` → S3/R2, `RPO ≤ 15m` ở GĐ4 `US-044`)**. |
| **Tầng 2 — Bảng Bảo lưu Trung hạn (90–180 ngày)** | *GĐ1–GĐ3*: `message_tombstones`, `audit_logs` (phân vùng tháng `audit_logs_YYYY_MM`).<br>*GĐ4 (`000004`)*: `telemetry_client_events` (phân vùng tháng `telemetry_client_events_YYYY_MM`, **0% PII / 0 cột ID người dùng**). | `DETACH CONCURRENTLY` + `DROP TABLE` theo tháng sau 90–180 ngày (`telemetry_client_events`: 30–90 ngày), tách hoàn toàn khỏi TTL 7–30 ngày. | Backup hàng ngày `message_tombstones` & `audit_logs` cùng Tầng 1 (`telemetry_client_events` loại trừ khỏi backup lõi giống Tầng 3). |
| **Tầng 3 — Bảng Tin nhắn Phân vùng TTL (14 ngày mặc định)** | `messages` (phân vùng theo ngày `messages_YYYY_MM_DD`, GĐ4 bổ sung cột `e2ee_ciphertext BYTEA NULL` zero-rewrite) + `message_idempotency` (tra cứu chống trùng 72 giờ). | `DETACH PARTITION CONCURRENTLY` + `DROP TABLE < 50 ms` khi quá TTL (`7–30` ngày, mặc định `14` ngày). | **Không bắt buộc backup** (dữ liệu đệm ngắn hạn; lịch sử dài hạn nằm tại Client SQLite). |

### 1.2. Sơ Đồ Thực Thể Liên Kết — PostgreSQL 18 (`erDiagram`)

```mermaid
erDiagram
    users ||--o{ user_devices : "owns"
    users ||--o{ revoked_device_events : "revocations"
    users ||--o{ user_blocks : "blocks"
    users ||--o{ abuse_reports : "submits"
    users ||--o{ conversation_members : "joins"
    users ||--o{ conversation_invites : "creates"
    users ||--o{ media_objects : "uploads"
    users ||--o{ user_media_quotas : "daily_quota"
    users ||--o{ password_reset_tokens : "resets"

    conversations ||--o{ conversation_members : "has_members"
    conversations ||--o{ conversation_invites : "has_invites"
    conversations ||--o{ media_objects : "stores_media"
    conversations ||--o{ message_tombstones : "tracks_revokes"
    conversations ||--o{ message_idempotency : "deduplicates"
    conversations ||--o{ messages : "daily_partitioned_ttl"

    users {
        uuid id PK
        varchar username UK
        varchar email UK
        text password_hash
        varchar display_name
        varchar status
        smallint failed_login_count
        timestamptz locked_until
        timestamptz created_at
    }

    user_devices {
        uuid id PK
        uuid user_id FK
        varchar platform
        int session_ver
        bytea refresh_token_hash
        uuid refresh_token_family_id
        timestamptz refresh_token_expires_at
        timestamptz revoked_at
        timestamptz last_seen_at
    }

    revoked_device_events {
        bigint id PK
        uuid device_id
        uuid user_id
        int revoked_session_ver
        varchar reason
        timestamptz revoked_at
        timestamptz expires_at
    }

    user_blocks {
        uuid blocker_id PK
        uuid blocked_id PK
        timestamptz created_at
    }

    abuse_reports {
        uuid id PK
        uuid reporter_id FK
        uuid target_user_id FK
        uuid conversation_id FK
        uuid message_id
        varchar reason_code
        varchar status
        timestamptz created_at
    }

    conversations {
        uuid id PK
        varchar conv_type
        varchar direct_pair_key UK
        varchar title
        bigint head_seq_id
        bigint min_retained_seq_id
        int timeline_epoch
        timestamptz last_message_at
    }

    conversation_members {
        uuid conversation_id PK
        uuid user_id PK
        varchar role
        bigint last_read_seq_id
        int last_read_epoch
        timestamptz muted_until
        timestamptz joined_at
    }

    conversation_invites {
        uuid id PK
        varchar code UK
        varchar invite_type
        uuid conversation_id FK
        uuid created_by FK
        int max_uses
        int used_count
        timestamptz expires_at
    }

    media_objects {
        uuid id PK
        varchar usage_scope
        uuid conversation_id FK
        uuid uploader_id FK
        varchar storage_backend
        varchar object_key UK
        bigint declared_size_bytes
        bigint actual_size_bytes
        varchar detected_mime
        varchar status
        timestamptz expires_at
    }

    user_media_quotas {
        uuid user_id PK
        date quota_date PK
        bigint used_bytes
        timestamptz updated_at
    }

    password_reset_tokens {
        uuid id PK
        uuid user_id FK
        bytea token_hash UK
        varchar issued_via
        timestamptz expires_at
        timestamptz used_at
    }

    message_tombstones {
        bigint id PK
        uuid conversation_id FK
        uuid server_msg_id
        int timeline_epoch
        bigint seq_id
        uuid revoked_by FK
        timestamptz revoked_at
        timestamptz expires_at
    }

    message_idempotency {
        uuid conversation_id PK
        uuid sender_id PK
        uuid client_msg_id PK
        uuid server_msg_id
        int timeline_epoch
        bigint seq_id
        timestamptz msg_created_at
        timestamptz expires_at
    }

    messages {
        uuid conversation_id PK
        int timeline_epoch PK
        bigint seq_id PK
        timestamptz created_at PK
        uuid server_msg_id UK
        uuid sender_id
        uuid client_msg_id
        varchar msg_type
        text body_text
        uuid media_id
        timestamptz edited_at
        timestamptz revoked_at
    }

    audit_logs {
        bigint id PK
        timestamptz created_at PK
        uuid actor_user_id
        uuid actor_device_id
        inet actor_ip
        varchar action
        varchar target_type
        uuid target_id
        jsonb metadata
    }
```

### 1.3. Giải Quyết Bẫy PostgreSQL Partitioning, Quy Tắc Chống Deadlock & Concurrency Boundaries

> **Bẫy kỹ thuật trên PostgreSQL**: Mọi ràng buộc `PRIMARY KEY` và `UNIQUE` trên bảng phân vùng (`PARTITION BY RANGE (created_at)`) **bắt buộc phải chứa cột khóa phân vùng `created_at`**. Do đó, nếu đặt `UNIQUE (conversation_id, sender_id, client_msg_id, created_at)` trực tiếp trên `messages`, một yêu cầu retry gửi lại đúng `client_msg_id` vượt qua ranh giới `00:00:00 UTC` (từ `2026-11-21T23:59:59.950Z` sang `2026-11-22T00:00:00.200Z`) sẽ rơi vào 2 phân vùng ngày khác nhau và **tạo ra 2 tin nhắn trùng lặp với 2 `seq_id` khác nhau**!

**Giải pháp chuẩn 100% hợp lệ DDL PostgreSQL 18**:
1. **Idempotency xuyên nửa đêm (`message_idempotency`)**: Tách bảng tra cứu nhẹ **không phân vùng** `message_idempotency` có khóa chính toàn cục `PRIMARY KEY (conversation_id, sender_id, client_msg_id)` (TTL 72 giờ — dài gấp nhiều lần mọi cửa sổ retry, dọn nền từng lô 1.000 dòng/phút với chỉ mục `idx_message_idempotency_expires`).
2. **Luồng ghi tin nhắn nguyên tử (Zero Duplicate, Zero `seq_id` Gap, Deadlock-Free)**:
   - **Bước 1 (Fast-path không khóa phòng)**: Tra `message_idempotency` theo `(conversation_id, sender_id, client_msg_id)`. Nếu có → trả ngay `ACK (is_duplicate=true)` không cần khóa bảng `conversations`.
   - **Bước 2 (Khóa tuần tự theo phòng)**: Mở transaction `BEGIN`, thực thi `SELECT head_seq_id, timeline_epoch FROM conversations WHERE id = $1 FOR UPDATE`.
   - **Bước 3 (Kiểm tra kép trong khóa)**: Tra lại `message_idempotency` (chặn tuyệt đối trường hợp 2 gói retry song song cùng lọt qua Bước 1). Nếu đã có → `COMMIT` và trả `ACK` cũ.
   - **Bước 4 (Ghi nguyên tử)**: Tăng `head_seq_id = head_seq_id + 1`, sinh `server_msg_id` (UUIDv7) và `now = NOW()`, ghi đồng thời vào `conversations`, `message_idempotency` và `messages` (tự định tuyến vào phân vùng `messages_YYYY_MM_DD`), sau đó `COMMIT`.
3. **Kỷ luật Chống Deadlock & Giữ Khóa DB Cực Ngắn (`MED-G2-01`)**:
   - **Cấm tuyệt đối mọi I/O mạng/HTTP bên trong transaction `FOR UPDATE`**: Toàn bộ lời gọi mạng ngoài (S3/R2 `HEAD`/`DeleteObject`, APNs/FCM Push, fanout WS, SFU IPC) bắt buộc thực thi **trước `BEGIN` hoặc sau `COMMIT`** để thời gian giữ kết nối trên pool `20–25` luôn `< 5 ms`.
   - **Khóa thứ tự xác định cho `BatchReadAck` đa phòng**: Khi xử lý `BatchReadAck` cập nhật `conversation_members.last_read_seq_id` cho nhiều phòng trong 1 transaction, bắt buộc sắp xếp danh sách `cursors` theo **`conversation_id ASC`** (hoặc dùng `UNNEST` đã sort) và chỉ cập nhật tiến (`WHERE last_read_epoch < $new_epoch OR (last_read_epoch = $new_epoch AND last_read_seq_id < $new_seq)`) để loại bỏ 100% nguy cơ Deadlock khi 2 thiết bị cùng đọc đồng thời.
4. **Truy vấn Đánh Trúng PK Phân Vùng Cho `EditMessage` & `RevokeMessage` (`BLK-G2-03`)**:
   - Vì cột `created_at TIMESTAMPTZ` lưu độ phân giải micro-giây (`µs`) còn Client gửi `original_created_at_ms` (`ms`), truy vấn tuyệt đối không dùng `created_at = ...` mà dùng **Partition Pruning theo biên ngày** kết hợp khóa chính đầy đủ `(conversation_id, timeline_epoch, seq_id)`:
     ```sql
     WHERE conversation_id = $1
       AND timeline_epoch  = $2
       AND seq_id          = $3
       AND server_msg_id   = $4
       AND created_at >= to_timestamp($5 / 1000.0) - INTERVAL '1 day'
       AND created_at <  to_timestamp($5 / 1000.0) + INTERVAL '2 days'
     ```
     Nhờ đó PostgreSQL tỉa chỉ còn 1–2 phân vùng ngày và đánh thẳng `PRIMARY KEY (conversation_id, timeline_epoch, seq_id, created_at)` trong `< 0.1 ms`.
5. **Atomic Quota Reservation Tại `POST /api/v1/media/presign-upload` (`HRK-G2-01`)**:
   - Để ngăn race condition bắn 50 yêu cầu `presign-upload` song song vượt trần `100 MiB/ngày/user`, Server thực hiện **giữ chỗ nguyên tử** tổng dung lượng `(declared_size_bytes + COALESCE(thumbnail_size_bytes, 0))` ngay trước khi ký Presigned PUT URL:
     ```sql
     INSERT INTO user_media_quotas (user_id, quota_date, used_bytes, updated_at)
     VALUES ($1, (NOW() AT TIME ZONE 'UTC')::DATE, $2, NOW())
     ON CONFLICT (user_id, quota_date)
     DO UPDATE SET
         used_bytes = user_media_quotas.used_bytes + EXCLUDED.used_bytes,
         updated_at = NOW()
     WHERE user_media_quotas.used_bytes + EXCLUDED.used_bytes <= 104857600
     RETURNING used_bytes;
     ```
     Nếu câu lệnh trả về `0 rows` → lập tức từ chối `429 QUOTA_EXCEEDED` và không cấp URL ký.

### 1.4. Đặc Tả DDL Đầy Đủ — PostgreSQL 18.7

Toàn bộ tên bảng, cột, khóa ngoại (`fk_*`), khóa duy nhất (`uq_*`) và chỉ mục (`idx_*`) tuân thủ 100% [coding-standards.md](file:///D:/Project/Idea/chat_videocall/docs/03-system-design/coding-standards.md) §2.

```sql
-- =============================================================================
-- TẦNG 1: BẢNG TRẠNG THÁI BỀN VỮNG (KHÔNG TTL — BACKUP ĐẦY ĐỦ HÀNG NGÀY)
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
    message_id       UUID, -- Tham chiếu logic (không đặt FK tới bảng phân vùng TTL)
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
-- Hỗ trợ GC dọn file mồ côi sau 24h & hết hạn TTL + Early Eviction (chỉ áp dụng cho usage_scope = 'MESSAGE')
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

-- =============================================================================
-- TẦNG 2: BẢNG BẢO LƯU TRUNG HẠN (90-180 NGÀY — TÁCH KHỎI TTL 7-30 NGÀY)
-- =============================================================================

CREATE TABLE message_tombstones (
    id               BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    conversation_id  UUID NOT NULL,
    server_msg_id    UUID NOT NULL,
    timeline_epoch   INT NOT NULL,
    seq_id           BIGINT NOT NULL,
    revoked_by       UUID,
    revoked_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at       TIMESTAMPTZ NOT NULL,
    CONSTRAINT fk_message_tombstones_conv FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE,
    CONSTRAINT fk_message_tombstones_user FOREIGN KEY (revoked_by) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT uq_message_tombstones_conv_msg UNIQUE (conversation_id, server_msg_id)
);

-- Tối ưu đồng bộ Tombstone theo khóa tăng dần `id` (`last_tombstone_id`), chống bỏ sót 100% do thứ tự commit MVCC (HRK-G2-02)
CREATE INDEX idx_message_tombstones_conv_id  ON message_tombstones (conversation_id, id);
CREATE INDEX idx_message_tombstones_expires  ON message_tombstones (expires_at);

-- Audit Log bất biến phân vùng theo tháng (90-180 ngày -> tối đa 6 phân vùng, DROP TABLE theo tháng)
CREATE TABLE audit_logs (
    id               BIGINT GENERATED ALWAYS AS IDENTITY,
    actor_user_id    UUID,
    actor_device_id  UUID,
    actor_ip         INET,
    action           VARCHAR(64) NOT NULL,
    target_type      VARCHAR(32),
    target_id        UUID,
    metadata         JSONB NOT NULL DEFAULT '{}'::JSONB,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (id, created_at)
) PARTITION BY RANGE (created_at);

CREATE INDEX idx_audit_logs_actor_created  ON audit_logs (actor_user_id, created_at DESC);
CREATE INDEX idx_audit_logs_action_created ON audit_logs (action, created_at DESC);

-- Ví dụ phân vùng tháng mẫu (job nền tự tạo trước 2 tháng)
CREATE TABLE audit_logs_2026_11 PARTITION OF audit_logs
    FOR VALUES FROM ('2026-11-01 00:00:00+00') TO ('2026-12-01 00:00:00+00');

-- =============================================================================
-- TẦNG 3: BẢNG TIN NHẮN PHÂN VÙNG THEO NGÀY (TTL 14 NGÀY) & BẢNG IDEMPOTENCY
-- =============================================================================

-- Bảng không phân vùng bảo đảm duy nhất toàn cục (conversation_id, sender_id, client_msg_id)
-- xuyên qua ranh giới 00:00 UTC giữa 2 phân vùng ngày của bảng `messages`!
CREATE TABLE message_idempotency (
    conversation_id  UUID NOT NULL,
    sender_id        UUID NOT NULL,
    client_msg_id    UUID NOT NULL,
    server_msg_id    UUID NOT NULL,
    timeline_epoch   INT NOT NULL,
    seq_id           BIGINT NOT NULL,
    msg_created_at   TIMESTAMPTZ NOT NULL,
    expires_at       TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (conversation_id, sender_id, client_msg_id),
    CONSTRAINT fk_message_idempotency_conv FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
);

CREATE INDEX idx_message_idempotency_expires ON message_idempotency (expires_at);

-- Bảng tin nhắn phân vùng theo ngày (100% hợp lệ quy tắc PostgreSQL 18: mọi PK/UQ đều chứa `created_at`)
CREATE TABLE messages (
    conversation_id  UUID NOT NULL,
    timeline_epoch   INT NOT NULL,
    seq_id           BIGINT NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    server_msg_id    UUID NOT NULL,
    sender_id        UUID NOT NULL,
    client_msg_id    UUID NOT NULL,
    msg_type         VARCHAR(24) NOT NULL,
    body_text        TEXT,
    media_id         UUID,
    reply_to_msg_id  UUID,
    metadata_json    JSONB NOT NULL DEFAULT '{}'::JSONB,
    edited_at        TIMESTAMPTZ,
    revoked_at       TIMESTAMPTZ,
    PRIMARY KEY (conversation_id, timeline_epoch, seq_id, created_at),
    CONSTRAINT uq_messages_server_msg_id_created UNIQUE (server_msg_id, created_at),
    CONSTRAINT chk_messages_type CHECK (msg_type IN ('TEXT', 'MEDIA', 'CALL_EVENT', 'SYSTEM_GROUP')),
    CONSTRAINT chk_messages_body_len CHECK (body_text IS NULL OR OCTET_LENGTH(body_text) <= 16384)
) PARTITION BY RANGE (created_at);

-- Index đồng bộ Delta siêu nhanh theo (conversation_id, timeline_epoch, seq_id) trên từng phân vùng
CREATE INDEX idx_messages_conv_epoch_seq ON messages (conversation_id, timeline_epoch, seq_id);

-- Index đồng bộ tin nhắn đã chỉnh sửa cho thiết bị offline khi reconnect (`last_edit_cursor_ms`, BLK-G2-03)
CREATE INDEX idx_messages_conv_edited ON messages (conversation_id, edited_at) WHERE edited_at IS NOT NULL;

-- Ví dụ phân vùng ngày mẫu (TTL GC Job tự tạo sẵn trước 3 ngày)
CREATE TABLE messages_2026_11_21 PARTITION OF messages
    FOR VALUES FROM ('2026-11-21 00:00:00+00') TO ('2026-11-22 00:00:00+00');
```

### 1.5. Toán Học Bảo Chứng Cho `min_retained_seq_id`, Job TTL GC & Khôi Phục Backup

#### Bất biến `min_retained_seq_id` (Chống Báo Động Giả 100%)
Trong cùng `timeline_epoch`, tại mọi thời điểm:
$$\text{min\_retained\_seq\_id} = \begin{cases} \min(\text{seq\_id còn trong } \texttt{messages}) & \text{nếu còn ít nhất 1 tin} \\ \text{head\_seq\_id} + 1 & \text{nếu toàn bộ tin đã bị } \texttt{DROP PARTITION} \end{cases}$$

Kiểm chứng toàn bộ 4 trường hợp khi Client gửi `(client_epoch, local_last_seq)`:
1. **Phòng im lặng > 14 ngày** (`head_seq_id = 50`, tất cả phân vùng đã drop → `min_retained_seq_id = 51`), Client có `local_last_seq = 50`:
   - `50 < 50` = **FALSE** → Trả **`UP_TO_DATE`** (0 báo động giả!).
2. **Client đã đồng bộ đến ngay trước phần còn giữ** (`head_seq_id = 60`, `min_retained_seq_id = 51`), Client có `local_last_seq = 50`:
   - `50 < 60` = TRUE, nhưng `50 + 1 < 51` = **FALSE** → Trả **`DELTA_AVAILABLE`** (kéo tiếp `51..60`, không mất tin!).
3. **Client tụt hậu quá cửa sổ TTL** (`head_seq_id = 60`, `min_retained_seq_id = 51`), Client có `local_last_seq = 49`:
   - `49 < 60` = TRUE **VÀ** `49 + 1 < 51` = TRUE → Trả **`SYNC_GAP_EXPIRED`** (tin 50 thực sự không còn!).
4. **Sau Restore Backup có `RPO > 0`** (`server_epoch = 2 > client_epoch = 1` hoặc `local_last_seq > head_seq_id`):
   - Trả **`TIMELINE_EPOCH_RESET (new_epoch=2, server_head_seq)`**.

#### Quy Trình Chạy TTL Partition GC Job (0% Race Window, 0% Write Lock)
Chạy mỗi ngày lúc `00:05 UTC` và khi khởi động server (lấy `ttl_days ∈ [7..30]`, mặc định `14`, từ `ArcSwap<RuntimeConfig>`):
1. **Tạo sẵn phân vùng tương lai**: Tạo `messages_YYYY_MM_DD` cho `today .. today + 3 ngày` (`CREATE TABLE IF NOT EXISTS`).
2. **Cập nhật `min_retained_seq_id` TRƯỚC khi tách phân vùng quá hạn** *(vì phân vùng quá 14 ngày là 100% bất biến — mọi `created_at` mới đều do `NOW()` sinh vào ngày hôm nay)*:
   ```sql
   WITH expired_bounds AS (
       SELECT conversation_id, timeline_epoch, MAX(seq_id) AS max_seq
       FROM messages_2026_11_06
       GROUP BY conversation_id, timeline_epoch
   )
   UPDATE conversations c
      SET min_retained_seq_id = GREATEST(c.min_retained_seq_id, e.max_seq + 1),
          updated_at = NOW()
     FROM expired_bounds e
    WHERE c.id = e.conversation_id
      AND c.timeline_epoch = e.timeline_epoch;
   ```
3. **Tách không khóa ghi & Xóa tức thì (< 50 ms)**:
   ```sql
   ALTER TABLE messages DETACH PARTITION messages_2026_11_06 CONCURRENTLY;
   DROP TABLE IF EXISTS messages_2026_11_06;
   ```
4. **Dọn dẹp bảng phụ trợ theo lô nhỏ (không giữ khóa lâu)**:
   - `message_idempotency`: Xóa từng lô `1.000` dòng hết hạn (`expires_at < NOW()`), nghỉ `100 ms`.
   - `revoked_device_events` & `password_reset_tokens`: Xóa bản ghi `expires_at < NOW() - INTERVAL '1 hour'`.
   - `media_objects`:
     - Mồ côi (`status = 'UPLOADING'` và `created_at < NOW() - INTERVAL '24 hours'`): gọi `ObjectStorage::delete_batch` xóa **cả `object_key` lẫn `thumbnail_object_key`** (lô 500–1.000, nghỉ 150 ms) → đổi `status = 'EXPIRED'`.
     - Hết hạn TTL (`status = 'READY'` và `usage_scope = 'MESSAGE'` và `expires_at < NOW()`): đánh dấu `status = 'EXPIRED'` (S3/R2 Lifecycle tự xóa vật lý trên prefix `msg/`; với `LocalFsStorage` thì xóa cả tệp chính và thumbnail cục bộ theo lô).
     - **Early Eviction (`LocalFsStorage`)**: Khi `media_disk_usage_pct > 75%`, tự chọn các bản ghi `status = 'READY' AND usage_scope = 'MESSAGE'` cũ nhất theo `idx_media_objects_gc_ready_exp` xóa vật lý cả main + thumbnail & đánh dấu `EXPIRED` cho đến khi đĩa về ≤ 65%.
   - `message_tombstones` & `audit_logs`: Xóa tombstone quá 180 ngày; `DETACH CONCURRENTLY` + `DROP TABLE audit_logs_YYYY_MM` quá 180 ngày.

#### Kịch Bản Restore Backup Bắt Buộc Tăng `timeline_epoch` (`US-042` AC#2)
```sql
-- Chạy tự động bởi deploy/backup/restore-with-epoch-bump.sh TRƯỚC KHI mở traffic chat-gateway:
BEGIN;
UPDATE system_metadata
   SET value = ((value::INT) + 1)::TEXT, updated_at = NOW()
 WHERE key = 'global_timeline_epoch';

UPDATE conversations
   SET timeline_epoch = timeline_epoch + 1,
       min_retained_seq_id = head_seq_id + 1,
       updated_at = NOW();
COMMIT;
```

### 1.6. Chiến Lược Tinh Chỉnh PostgreSQL 18 & Zero-Downtime Migration

| Tham số `postgresql.conf` | VPS 2 GB (GĐ1–GĐ2, ≤ 450 MB Peak RSS) | VPS 4 GB (GĐ3, ≤ 850 MB Peak RSS) |
| :--- | :--- | :--- |
| `shared_buffers` | `256MB` | `512MB` |
| `effective_cache_size` | `512MB` | `1536MB` |
| `max_connections` | `25` *(Rust `sqlx` pool khóa cứng `20`)* | `30` *(Rust `sqlx` pool khóa cứng `25`)* |
| `work_mem` | `4MB` | `6MB` |
| `maintenance_work_mem` | `64MB` | `128MB` |
| `wal_compression` | `zstd` | `zstd` |
| `checkpoint_completion_target` | `0.9` | `0.9` |

**Kế hoạch Migration & Zero-Downtime (`sqlx::migrate!`)**:
- Mọi file migration đặt tại `server/migrations/YYYYMMDDHHMMSS_<mo_ta>.sql`, kiểm tra biên dịch tĩnh với `SQLX_OFFLINE=true`.
- Áp dụng nghiêm ngặt **Expand-and-Contract**:
  1. Thêm cột mới phải là `NULLABLE` hoặc có hằng số `DEFAULT` (PostgreSQL 11+ metadata-only tức thì, 0 table rewrite).
  2. Mọi lệnh tạo index trên bảng sản xuất đều dùng `CREATE INDEX CONCURRENTLY` (khai báo `-- no-transaction` cho SQLx).
  3. Mọi constraint mới trên bảng hiện hữu thêm bằng `ADD CONSTRAINT ... NOT VALID` sau đó `VALIDATE CONSTRAINT` để không khóa `ACCESS EXCLUSIVE`.
  4. Không xóa/đổi tên cột trong cùng bản phát hành đang dùng cột đó; tách sang bản phát hành kế tiếp sau khi hoàn tất rolling deploy / drain.

### 1.7. Đặc Tả PG18 Migration Giai Đoạn 4 (`20261124000004_phase4_e2ee_telemetry_and_sharding.sql`)

Migration thứ 4 bổ sung trọn vẹn lược đồ **E2EE (`US-033`)**, **Remote Client Telemetry Zero-PII (`US-043`)**, **Multi-Region Media Directory (`US-044`)** và **Sharding / Read Replicas (`US-044`)** mà tuân thủ tuyệt đối chuẩn **Expand-and-Contract zero-rewrite** (0 phá vỡ GĐ1–GĐ3, 0 `ACCESS EXCLUSIVE` kéo dài trên bảng `messages` & `conversations` hiện có).

#### Sơ Đồ Thực Thể Mở Rộng GĐ4 — PostgreSQL 18 (`erDiagram`)

```mermaid
erDiagram
    users ||--o{ e2ee_identity_keys : "owns_device_identity"
    user_devices ||--o| e2ee_identity_keys : "bound_to_device"
    e2ee_identity_keys ||--o{ e2ee_signed_prekeys : "signs_spk"
    e2ee_identity_keys ||--o{ e2ee_one_time_prekeys : "provisions_opk"
    conversations ||--o| conversation_e2ee_state : "e2ee_config"
    conversations ||--o{ e2ee_sender_key_distributions : "sender_keys"

    e2ee_identity_keys {
        uuid user_id PK
        uuid device_id PK
        int registration_id
        bytea identity_sign_pub
        bytea identity_dh_pub
        int key_version
        timestamptz updated_at
    }

    e2ee_signed_prekeys {
        uuid user_id PK
        uuid device_id PK
        int key_id PK
        bytea public_key
        bytea signature
        boolean is_active
        timestamptz expires_at
    }

    e2ee_one_time_prekeys {
        uuid user_id PK
        uuid device_id PK
        int key_id PK
        bytea public_key
        timestamptz claimed_at
        uuid claimed_by_user_id
    }

    e2ee_sender_key_distributions {
        bigint id PK
        uuid conversation_id FK
        uuid sender_user_id FK
        uuid sender_device_id FK
        uuid recipient_user_id FK
        uuid recipient_device_id FK
        int key_generation
        int sframe_epoch
        bytea encrypted_payload
        timestamptz expires_at
    }

    conversation_e2ee_state {
        uuid conversation_id PK
        boolean e2ee_enabled
        varchar cipher_suite
        boolean sframe_enabled
        int current_sframe_epoch
        uuid enabled_by_user_id FK
        timestamptz updated_at
    }

    telemetry_client_events {
        bigint id PK
        timestamptz recorded_at PK
        varchar event_kind
        varchar platform
        varchar app_version
        varchar region_hint
        varchar transport_mode
        int sample_rate_bps
        boolean crash_free
        int cold_start_ms
        int sqlite_busy_count
        bigint wal_size_bytes
    }

    media_region_endpoints {
        varchar region_code PK
        varchar display_name
        varchar sfu_signaling_endpoint
        jsonb turn_urls_json
        smallint priority_weight
        varchar health_status
        smallint cpu_core_pct
        int active_rooms
        timestamptz last_heartbeat_at
    }

    cluster_shard_map {
        smallint shard_id PK
        int hash_range_start
        int hash_range_end
        varchar primary_dsn_key
        jsonb replica_dsn_keys
        varchar status
        timestamptz updated_at
    }
```

#### Đặc Tả DDL Đầy Đủ — `server/migrations/20261124000004_phase4_e2ee_telemetry_and_sharding.sql`

```sql
-- =============================================================================
-- GIAI ĐOẠN 4 MIGRATION: E2EE, ZERO-PII TELEMETRY, MULTI-REGION MEDIA & SHARDING
-- Tệp: server/migrations/20261124000004_phase4_e2ee_telemetry_and_sharding.sql
-- Chuẩn: Expand-and-Contract Zero-Rewrite (PG18.7, 100% tương thích ngược GĐ1-GĐ3)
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
```

**Bổ sung dọn rác & WAL Archiving GĐ4 (`US-044`, `RPO <= 15m`)**:
- Job `ttl_gc` mở rộng dọn theo lô nhỏ `1.000` dòng: `e2ee_one_time_prekeys` (`claimed_at < NOW() - INTERVAL '7 days'`), `e2ee_sender_key_distributions` (`expires_at < NOW()`), và tạo trước + `DETACH CONCURRENTLY` + `DROP TABLE telemetry_client_events_YYYY_MM` quá `90` ngày.
- Cấu hình PostgreSQL 18 cụm GĐ4 cho `RPO <= 15 phút`: `wal_level = replica`, `archive_mode = on`, `archive_timeout = 900` (15 phút), `archive_command = '/usr/local/bin/wal-archive-s3.sh %p %f'` (đẩy segment WAL mã hóa AEAD qua `chat-admin-cli backup-seal` lên S3/R2), và `hot_standby = on` trên Read Replicas phục vụ `ReadReplicaSelector`.

---

## Phần 2 — Client Local SQLite Schema (`core-sdk` Private Sandbox)

### 2.1. Kiến Trúc `DbConnectionFactory`, PRAGMAs & Pure-Rust Encrypting VFS (`ADR-002`, `ADR-010`, `G1-D4`, `G3-P3-D2`)

Toàn bộ kết nối SQLite nằm **độc quyền bên trong `core-sdk` Rust** tại thư mục **private sandbox của Main App**:
- **Windows**: `%LOCALAPPDATA%\ChatVideoCall\data\chat_core.db`
- **macOS**: `~/Library/Application Support/ChatVideoCall/chat_core.db`
- **Linux**: `$XDG_DATA_HOME/chat-videocall/chat_core.db`
- **Android**: `<context.filesDir>/chat_core.db`
- **iOS**: `<AppPrivateContainer>/Library/Application Support/chat_core.db` *(**Nghiêm cấm** đặt trong App Group chia sẻ với NSE — chống crash `0xdead10cc` & trần Jetsam 24 MB; GĐ4 NSE chỉ ghi các tệp phẳng `*.spool.enc` AEAD độc lập trong App Group)*.

**Quyết định kiến trúc Mã hóa SQLite GĐ4 (`ADR-010` — `0` OpenSSL, `100%` Offline `Cargo.lock`)**:
- **KHÔNG** sử dụng feature `bundled-sqlcipher-vendored-openssl` (vốn kéo `openssl-sys` vi phạm chính sách `0` OpenSSL toàn kho và làm gãy cross-compile chéo 5 OS không có Perl/OpenSSL C toolchain).
- Thay vào đó, `core-sdk` triển khai **Pure-Rust Encrypting VFS Shim** tại **`core-sdk/src/storage/encrypted_vfs.rs`** (`<= 320` dòng, đăng ký làm ngoại lệ `unsafe` C-FFI thứ 2 cùng `fts_vi.rs` trong `scripts/check-dependency-policy.{ps1,sh}`), sử dụng 100% crate đã có sẵn trong `Cargo.lock` (`chacha20 0.10.2`, `hkdf 0.13.0`, `ring 0.17.14`, `sha2 0.11.1`, `zeroize 1.9.2`, `rand 0.10.4`):
  1. **Cơ chế VFS Shim (`"chat_chacha20_vfs"`)**: Đăng ký một `sqlite3_vfs` bọc VFS gốc của hệ điều hành (`unix` / `win32`). Mọi lệnh đọc/ghi `xRead`/`xWrite` trên `SQLITE_OPEN_MAIN_DB` (từng trang `4.096` byte), `SQLITE_OPEN_WAL` (phần trang payload sau header khung WAL) và `SQLITE_OPEN_MAIN_JOURNAL` đều đi qua bộ lọc `ChaCha20` trong suốt trước khi chạm xuống hệ thống tệp.
  2. **Sidecar `.keymeta` Xác thực AEAD (`ring::aead::CHACHA20_POLY1305`)**:
     - Khóa chủ 32 byte (`master_key`, bọc `ZeroizeOnDrop`) sinh bằng `OsRng` và lưu trong OS Keychain/Keystore (`SecretStore`).
     - Bên cạnh `chat_core.db`, tạo tệp sidecar **`chat_core.db.keymeta`** (`chmod 0600`) gồm: `magic = b"CHDBV1\0\0"` (`8 B`), `version = 1u32` (`4 B`), `page_size = 4096u32` (`4 B`), `db_salt` (`32 B` ngẫu nhiên), `nonce` (`12 B`) và bản mã AEAD `ChaCha20-Poly1305` xác thực khóa canary (AAD = `magic || version || page_size || db_salt`).
     - Trước khi SQLite đọc trang đầu tiên, `encrypted_vfs.rs` giải mã xác thực `.keymeta` bằng `HKDF-SHA256(master_key, db_salt, b"chat-vfs-v1|keymeta")`; sai khóa hoặc tệp bị sửa 1 bit → **fail-closed tức thì** (không bao giờ mở hoặc làm hỏng dữ liệu).
  3. **Dẫn xuất khóa theo vai trò tệp & Bảo toàn hiệu năng FTS5**:
     - Tách khóa con độc lập cho từng tệp bằng `HKDF-SHA256(master_key, db_salt, b"chat-vfs-v1|" || role)` (`main`, `wal`, `journal`).
     - Nonce 12 byte cho từng trang/khối dẫn xuất tất định từ `(role_tag[4B] || page_or_frame_index_le[8B])` (và thế hệ salt cập nhật mỗi lần rekey); bảo đảm **0 byte chuỗi `"SQLite format 3\0"`** hay văn bản tin nhắn thuần xuất hiện trên cả `.db` lẫn `-wal`!
     - Giữ nguyên **100% `PRAGMA journal_mode = WAL`**, **`SqliteReadOnlyPool` (2–4 kết nối đọc song song, `0` `SQLITE_BUSY`)**, `PRAGMA mmap_size = 0`, và **Custom Rust FTS5 `vi_norm`** (**P95 ≤ 30 ms** Desktop / **≤ 60 ms** Mobile trên 100.000 tin nhắn!).

**Trình tự khởi tạo bắt buộc trong `DbConnectionFactory::open_writer()` và `open_reader_pool()`**:
```sql
-- [GĐ4 Encrypting VFS]:
-- Khi `encryption_key_hex` được cung cấp (từ OS Keychain / mobile_db_key_hex):
--   1. Xác thực sidecar `chat_core.db.keymeta` (AEAD ChaCha20-Poly1305).
--   2. Mở kết nối bằng `Connection::open_with_flags_and_vfs(path, flags, "chat_chacha20_vfs")`.
--   3. Khóa `PRAGMA page_size = 4096;` trước khi khởi tạo trang đầu tiên.

-- [Áp dụng trên Single-Writer Connection]:
PRAGMA page_size = 4096;
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
PRAGMA auto_vacuum = INCREMENTAL;
PRAGMA temp_store = MEMORY;
PRAGMA cache_size = -16000;   -- 16 MB Desktop | -8000 (8 MB) Mobile
PRAGMA mmap_size = 0;         -- Bắt buộc 0: chống đội phys_footprint/PSS & bắt buộc cho Encrypting VFS!

-- [Áp dụng trên SqliteReadOnlyPool nội bộ (2-4 kết nối)]:
-- Không dùng r2d2/r2d2_sqlite; dùng `SqliteReadOnlyPool` nội bộ (Semaphore + Mutex<Vec<Connection>>
-- + spawn_blocking) mở qua cùng `DbConnectionFactory` (và cùng VFS `"chat_chacha20_vfs"` ở GĐ4).
-- Mở bằng cờ SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX
PRAGMA query_only = ON;
PRAGMA busy_timeout = 5000;
PRAGMA cache_size = -8000;
PRAGMA mmap_size = 0;
```
- **Đăng ký Custom FTS5 Tokenizer `vi_norm`**: Ngay sau PRAGMA, `DbConnectionFactory` gọi `fts_vi::register_vi_norm_tokenizer(&conn)?` trên **mọi kết nối** (cả Writer lẫn từng kết nối trong Reader Pool).
- **Quy trình Encrypt-in-Place Migration nguyên tử GĐ1–GĐ3 → GĐ4 (`US-032`, `G1-D4`, `ADR-010`)**:
  1. `DbConnectionFactory::is_plaintext_sqlite_header(db_path)` kiểm tra 16 byte đầu của `chat_core.db`: nếu khớp `"SQLite format 3\0"` và `encryption_key_hex` được kích hoạt:
  2. Sinh khóa ngẫu nhiên 32 byte (`OsRng`, nếu chưa có sẵn) và lưu bền vững vào OS Keychain (`SecretStore`) **trước** khi bắt đầu chuyển đổi.
  3. Mở kết nối tạm thời vào DB plaintext nguồn, thực thi `PRAGMA wal_checkpoint(TRUNCATE)` để dồn toàn bộ `-wal` vào tệp chính rồi đóng sạch mọi kết nối đọc/ghi cũ.
  4. Khởi tạo sidecar tạm `chat_core.db.enc.tmp.keymeta` và mở đích `chat_core.db.enc.tmp` qua VFS `"chat_chacha20_vfs"`; sao chép toàn bộ trang dữ liệu bằng **SQLite Online Backup API** (`rusqlite::backup::Backup`, lô `64` trang/bước — giữ nguyên `user_version`, triggers, `fts_messages`, không nạp toàn DB vào RAM).
  5. Mở kiểm chứng `chat_core.db.enc.tmp` bằng `"chat_chacha20_vfs"`, xác nhận `PRAGMA integrity_check` = `"ok"`, truy vấn thử `fts_messages`, và xác nhận 16 byte đầu **không** còn là `"SQLite format 3\0"`.
  6. `fs::rename` nguyên tử thay thế `chat_core.db.keymeta` và `chat_core.db`, xóa các tệp `-wal`/`-shm` plaintext cũ. Nếu crash ở bất kỳ bước nào trước bước 6 → tệp plaintext gốc còn nguyên vẹn 100%, lần mở sau chạy lại idempotent!

### 2.2. Sơ Đồ Thực Thể Liên Kết — Client SQLite (`erDiagram`)

```mermaid
erDiagram
    conversations ||--o{ conversation_members_cache : "members"
    conversations ||--o{ messages : "stores_with_epoch"
    conversations ||--|| sync_state : "sync_cursor"
    conversations ||--o{ outbox_queue : "pending_ops"
    conversations ||--o{ media_cache : "cached_files"
    messages ||--|| fts_messages : "external_content_vi_norm"

    local_meta {
        text key PK
        text value
    }

    users_cache {
        text id PK
        text username
        text display_name
        text avatar_media_id
        integer is_blocked
        integer updated_at_ms
    }

    conversations {
        text id PK
        text conv_type
        text title
        text my_role
        integer current_epoch
        integer server_head_seq
        integer last_read_seq_id
        integer unread_count
        integer last_message_at_ms
    }

    conversation_members_cache {
        text conversation_id PK
        text user_id PK
        text role
        integer joined_at_ms
    }

    sync_state {
        text conversation_id PK
        integer timeline_epoch
        integer local_last_seq
        integer gap_fill_from_seq
        integer gap_fill_to_seq
        text sync_status
        integer last_synced_at_ms
    }

    messages {
        integer local_rowid PK
        text server_msg_id UK
        text client_msg_id UK
        text conversation_id FK
        integer timeline_epoch
        integer seq_id
        integer seq_sub_order
        text sender_id
        text msg_type
        text body_text
        text media_id
        text send_status
        integer edited_at_ms
        integer revoked_at_ms
        integer created_at_ms
    }

    fts_messages {
        text body_text
    }

    outbox_queue {
        integer id PK
        text client_msg_id UK
        text conversation_id FK
        text payload_type
        blob payload_blob
        text local_file_path
        text status
        integer attempt_count
        integer next_retry_at_ms
        text last_error_code
    }

    media_cache {
        text media_id PK
        text conversation_id FK
        text file_name
        text mime_type
        integer size_bytes
        text local_path
        text thumbnail_path
        text download_status
        integer last_accessed_at_ms
    }
```

### 2.3. Đặc Tả DDL Đầy Đủ — Client SQLite (Khóa Tổ Hợp `timeline_epoch` & FTS5 `vi_norm`)

```sql
-- =============================================================================
-- CLIENT SQLITE SCHEMA (core-sdk PRIVATE SANDBOX — PRAGMA user_version = 1)
-- =============================================================================

CREATE TABLE local_meta (
    key    TEXT PRIMARY KEY NOT NULL,
    value  TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE users_cache (
    id               TEXT PRIMARY KEY NOT NULL,
    username         TEXT NOT NULL,
    display_name     TEXT NOT NULL,
    avatar_media_id  TEXT,
    is_blocked       INTEGER NOT NULL DEFAULT 0 CHECK (is_blocked IN (0, 1)),
    updated_at_ms    INTEGER NOT NULL
) WITHOUT ROWID;

CREATE INDEX idx_users_cache_username ON users_cache (username COLLATE NOCASE);

CREATE TABLE conversations (
    id                    TEXT PRIMARY KEY NOT NULL,
    conv_type             TEXT NOT NULL CHECK (conv_type IN ('DIRECT', 'GROUP')),
    title                 TEXT,
    avatar_media_id       TEXT,
    my_role               TEXT NOT NULL DEFAULT 'MEMBER' CHECK (my_role IN ('OWNER', 'ADMIN', 'MEMBER')),
    current_epoch         INTEGER NOT NULL DEFAULT 1,
    server_head_seq       INTEGER NOT NULL DEFAULT 0,
    last_read_seq_id      INTEGER NOT NULL DEFAULT 0,
    unread_count          INTEGER NOT NULL DEFAULT 0,
    muted_until_ms        INTEGER,
    last_message_preview  TEXT,
    last_message_at_ms    INTEGER,
    updated_at_ms         INTEGER NOT NULL
) WITHOUT ROWID;

-- Tối ưu Cold-Start UI: hiện danh sách phòng mới nhất tức thì <= 800-1000 ms (US-008)
CREATE INDEX idx_conversations_last_msg ON conversations (last_message_at_ms DESC, id);

CREATE TABLE conversation_members_cache (
    conversation_id  TEXT NOT NULL,
    user_id          TEXT NOT NULL,
    role             TEXT NOT NULL CHECK (role IN ('OWNER', 'ADMIN', 'MEMBER')),
    joined_at_ms     INTEGER NOT NULL,
    PRIMARY KEY (conversation_id, user_id),
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
) WITHOUT ROWID;

-- Theo dõi con trỏ đồng bộ & trạng thái vá lỗ hổng (Gap-Fill / Recovery) từng phòng
CREATE TABLE sync_state (
    conversation_id    TEXT PRIMARY KEY NOT NULL,
    timeline_epoch     INTEGER NOT NULL DEFAULT 1,
    local_last_seq     INTEGER NOT NULL DEFAULT 0,
    gap_fill_from_seq  INTEGER,
    gap_fill_to_seq    INTEGER,
    sync_status        TEXT NOT NULL DEFAULT 'IDLE'
        CHECK (sync_status IN ('IDLE', 'SYNCING_DELTA', 'RECOVERING_GAP', 'RECOVERING_EPOCH')),
    last_synced_at_ms  INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
) WITHOUT ROWID;

-- Bảng tin nhắn cục bộ:
-- 1) `local_rowid INTEGER PRIMARY KEY AUTOINCREMENT` là khóa neo cho FTS5 External Content (`content_rowid`).
-- 2) Khóa duy nhất tổ hợp `(conversation_id, timeline_epoch, seq_id)` (Guardrail #2) ngăn đụng khóa sau TIMELINE_EPOCH_RESET.
-- 3) `seq_sub_order`: 0 = tin thật; 1 = dấu mốc UI (SYSTEM_SYNC_GAP / SYSTEM_EPOCH_RESET) — BẮT BUỘC `seq_id IS NOT NULL`
--    để chống bẫy `NULL != NULL` trên `uq_messages_markers` và đảm bảo hiển thị đúng vị trí trên `idx_messages_timeline_page`:
--      * `SYSTEM_SYNC_GAP`: gắn `(timeline_epoch = server_epoch, seq_id = min_retained_seq - 1, seq_sub_order = 1)`
--        (luôn nằm chặt giữa lịch sử cũ <= local_last_seq và cửa sổ TTL còn lại >= min_retained_seq).
--      * `SYSTEM_EPOCH_RESET`: gắn `(timeline_epoch = new_epoch, seq_id = 0, seq_sub_order = 1)`
--        (vì mọi tin thật có seq_id >= 1, dấu mốc (new_epoch, 0, 1) LUÔN nằm chặt sau toàn bộ nhánh old_epoch
--         và trước mọi tin mới của new_epoch — bất biến và 100% idempotent dù phát sinh tin mới giữa lúc nối lại!).
CREATE TABLE messages (
    local_rowid      INTEGER PRIMARY KEY AUTOINCREMENT,
    server_msg_id    TEXT,
    client_msg_id    TEXT NOT NULL,
    conversation_id  TEXT NOT NULL,
    timeline_epoch   INTEGER NOT NULL DEFAULT 1,
    seq_id           INTEGER,
    seq_sub_order    INTEGER NOT NULL DEFAULT 0 CHECK (seq_sub_order IN (0, 1)),
    sender_id        TEXT NOT NULL,
    msg_type         TEXT NOT NULL CHECK (
        msg_type IN ('TEXT', 'MEDIA', 'CALL_EVENT', 'SYSTEM_GROUP', 'SYSTEM_SYNC_GAP', 'SYSTEM_EPOCH_RESET')
    ),
    body_text        TEXT,
    media_id         TEXT,
    reply_to_msg_id  TEXT,
    metadata_json    TEXT NOT NULL DEFAULT '{}',
    send_status      TEXT NOT NULL DEFAULT 'SENT' CHECK (
        send_status IN ('SENDING', 'SENT', 'FAILED_RETRYABLE', 'FAILED_NO_PERMISSION', 'FAILED_PAYLOAD_TOO_LARGE')
    ),
    edited_at_ms     INTEGER,
    revoked_at_ms    INTEGER,
    created_at_ms    INTEGER NOT NULL,
    CONSTRAINT chk_messages_marker_seq CHECK (
        (seq_sub_order = 0) OR (seq_sub_order = 1 AND seq_id IS NOT NULL)
    ),
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
);

-- Guardrail #2: Khóa tổ hợp có timeline_epoch cho toàn bộ tin nhắn thật từ Server
CREATE UNIQUE INDEX uq_messages_conv_epoch_seq
    ON messages (conversation_id, timeline_epoch, seq_id)
    WHERE seq_id IS NOT NULL AND seq_sub_order = 0;

-- Bảo đảm idempotency dấu mốc SYNC_GAP / EPOCH_RESET khi phục hồi bị gián đoạn (US-014 AC#4)
CREATE UNIQUE INDEX uq_messages_markers
    ON messages (conversation_id, timeline_epoch, seq_id, msg_type)
    WHERE seq_sub_order = 1;

CREATE UNIQUE INDEX uq_messages_server_msg_id
    ON messages (server_msg_id)
    WHERE server_msg_id IS NOT NULL;

CREATE UNIQUE INDEX uq_messages_conv_client_msg
    ON messages (conversation_id, client_msg_id);

-- Phân trang lịch sử tin đã commit & Jump-to-Context không nạp 100k tin vào RAM (US-015 AC#3)
CREATE INDEX idx_messages_timeline_page
    ON messages (conversation_id, timeline_epoch DESC, seq_id DESC, seq_sub_order DESC, local_rowid DESC)
    WHERE seq_id IS NOT NULL;

-- Tách riêng tin Optimistic / Pending (seq_id IS NULL) để luôn hiển thị cuối phòng chat không bị NULL-sort sai vị trí
CREATE INDEX idx_messages_pending_outbox
    ON messages (conversation_id, created_at_ms ASC, local_rowid ASC)
    WHERE seq_id IS NULL;

-- =============================================================================
-- FTS5 EXTERNAL CONTENT + CUSTOM RUST VIETNAMESE TOKENIZER `vi_norm` (Guardrail #3)
-- =============================================================================
-- Không nhân đôi cột văn bản không dấu; giữ nguyên văn bản có dấu gốc trong `messages.body_text`
-- để FTS5 snippet() / highlight() trích xuất đúng cụm tiếng Việt có dấu.
CREATE VIRTUAL TABLE fts_messages USING fts5(
    body_text,
    content='messages',
    content_rowid='local_rowid',
    tokenize='vi_norm'
);

-- Trigger chèn mới: chỉ lập chỉ mục tin có nội dung văn bản & chưa bị thu hồi
CREATE TRIGGER trg_messages_ai AFTER INSERT ON messages
WHEN NEW.body_text IS NOT NULL
 AND NEW.revoked_at_ms IS NULL
 AND NEW.msg_type IN ('TEXT', 'MEDIA')
BEGIN
    INSERT INTO fts_messages(rowid, body_text)
    VALUES (NEW.local_rowid, NEW.body_text);
END;

-- Trigger cập nhật (Sửa tin US-011 AC#1 hoặc Thu hồi tin / Áp dụng Tombstone US-011 AC#2-3):
-- Xóa bản ghi FTS5 cũ (nếu trước đó đã lập chỉ mục) và chỉ chèn lại nếu tin CHƯA bị thu hồi!
CREATE TRIGGER trg_messages_au AFTER UPDATE OF body_text, revoked_at_ms ON messages
BEGIN
    INSERT INTO fts_messages(fts_messages, rowid, body_text)
    SELECT 'delete', OLD.local_rowid, OLD.body_text
    WHERE OLD.body_text IS NOT NULL
      AND OLD.revoked_at_ms IS NULL
      AND OLD.msg_type IN ('TEXT', 'MEDIA');

    INSERT INTO fts_messages(rowid, body_text)
    SELECT NEW.local_rowid, NEW.body_text
    WHERE NEW.body_text IS NOT NULL
      AND NEW.revoked_at_ms IS NULL
      AND NEW.msg_type IN ('TEXT', 'MEDIA');
END;

-- Trigger xóa cứng dòng tin nhắn
CREATE TRIGGER trg_messages_ad AFTER DELETE ON messages
WHEN OLD.body_text IS NOT NULL
 AND OLD.revoked_at_ms IS NULL
 AND OLD.msg_type IN ('TEXT', 'MEDIA')
BEGIN
    INSERT INTO fts_messages(fts_messages, rowid, body_text)
    VALUES ('delete', OLD.local_rowid, OLD.body_text);
END;

-- =============================================================================
-- HÀNG ĐỢI NGOẠI TUYẾN (OUTBOX) & BỘ ĐỆM TỆP ĐÍNH KÈM (MEDIA CACHE)
-- =============================================================================

CREATE TABLE outbox_queue (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    client_msg_id     TEXT NOT NULL UNIQUE,
    conversation_id   TEXT NOT NULL,
    payload_type      TEXT NOT NULL CHECK (payload_type IN ('SEND_TEXT', 'SEND_MEDIA', 'EDIT_MSG', 'REVOKE_MSG')),
    payload_blob      BLOB NOT NULL,
    local_file_path   TEXT, -- Lưu đường dẫn file gốc, tuyệt đối không nhét 25 MB BLOB vào SQLite!
    status            TEXT NOT NULL DEFAULT 'PENDING'
        CHECK (status IN ('PENDING', 'IN_FLIGHT', 'FAILED_PERMANENT')),
    attempt_count     INTEGER NOT NULL DEFAULT 0,
    next_retry_at_ms  INTEGER NOT NULL,
    last_error_code   TEXT,
    created_at_ms     INTEGER NOT NULL,
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
);

-- Lọc nhanh các mục sẵn sàng gửi lại, tự động bỏ qua các mục FAILED_PERMANENT (US-016 AC#4)
CREATE INDEX idx_outbox_queue_ready
    ON outbox_queue (next_retry_at_ms ASC, id ASC)
    WHERE status = 'PENDING';

CREATE TABLE media_cache (
    media_id             TEXT PRIMARY KEY NOT NULL,
    conversation_id      TEXT NOT NULL,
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
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
) WITHOUT ROWID;

-- Hỗ trợ dọn LRU cache tệp tạm khi bộ nhớ thiết bị < 50 MB (US-031 AC#3)
CREATE INDEX idx_media_cache_lru
    ON media_cache (last_accessed_at_ms ASC)
    WHERE download_status = 'READY';
```

### 2.4. Đặc Tả Kỹ Thuật Custom Rust FTS5 Tokenizer `vi_norm` (`core-sdk/src/storage/fts_vi.rs`)

Nhằm giải quyết triệt để **Guardrail #3** (`US-015` AC#2 — tiếng Việt không dấu kể cả `đ/Đ ↔ d`, P95 ≤ 30 ms Desktop / ≤ 60 ms Mobile trên 100.000 tin nhắn mà không nhân đôi cột lưu trữ):
1. **Quy trình Tokenize trong `xTokenize(pCtx, flags, pText, nText, xToken)`**:
   - Duyệt chuỗi UTF-8 nguồn theo ranh giới từ (`char::is_alphanumeric()`), ghi nhận chính xác cặp vị trí byte gốc `(start_byte, end_byte)` trên `pText`.
   - Với từng token thô: thực hiện chuẩn hóa bằng `unicode_normalization::UnicodeNormalization::nfd()`:
     - Loại bỏ toàn bộ ký tự dấu kết hợp thuộc dải Combining Diacritical Marks (`'\u{0300}'..='\u{036F}'`).
     - Ánh xạ trực tiếp **`'đ'` (`U+0111`) → `'d'`** và **`'Đ'` (`U+0110`) → `'d'`**.
     - Chuyển toàn bộ sang chữ thường (`to_lowercase()`).
   - Gọi callback `xToken(pCtx, 0, norm_ptr, norm_len, start_byte, end_byte)` với **đúng byte offset của chuỗi gốc** để SQLite `snippet(fts_messages, 0, '<b>', '</b>', '…', 12)` tô đậm chính xác từ có dấu gốc (vd: gõ `"dong ho"` sẽ trả về `"<b>ĐỒNG HỒ</b>"`!).
2. **Chống lỗi cú pháp truy vấn FTS5 & Đầu vào rỗng (`US-015` AC#3, `MED-G2-04`)**:
   - Mọi chuỗi tìm kiếm từ người dùng đi qua hàm `sanitize_fts5_query(input) -> Option<String>` tách các token chữ-số an toàn, bao từng token trong nháy kép (`"token"*`), loại bỏ hoàn toàn các toán tử phá cú pháp (`"`, `*`, `OR`, `AND`, `NOT`, `-`, `NEAR`, `^`).
   - **Bắt buộc kiểm tra rỗng sớm**: Nếu người dùng nhập toàn khoảng trắng hoặc ký tự đặc biệt (vd: `"*** --- ???"`) khiến danh sách token sau khi lọc bằng 0 (`sanitize_fts5_query` trả `None`), hàm `search_messages_fts` **trả ngay `Ok(vec![])` ở tầng Rust mà không thực thi câu SQL `MATCH`** (tránh tuyệt đối chuỗi `""*` gây `fts5: syntax error`).
3. **Kỷ luật Bảo trì WAL & `SQLITE_BUSY = 0` (`US-008`)**:
   - Single-Writer OS Thread chia nhỏ lô đồng bộ tối đa **500–1.000 dòng / 1 transaction `BEGIN IMMEDIATE`**.
   - Chủ động gọi `PRAGMA wal_checkpoint(PASSIVE)` mỗi 1.000 trang WAL ghi mới, và `PRAGMA wal_checkpoint(TRUNCATE)` + `PRAGMA incremental_vacuum(200)` khi app vào trạng thái nghỉ hoặc đang sạc pin.

### 2.5. Client SQLite Schema `v2` (`PRAGMA user_version = 2` — Giai Đoạn 4)

Nâng cấp forward-only an toàn từ `user_version = 1` → `2` trong `core-sdk/src/storage/migrations.rs` (thực thi nguyên tử trong `TransactionBehavior::Immediate`, bảo toàn 100% lịch sử chat, FTS5 `vi_norm`, và Outbox từ GĐ1–GĐ3):

#### Sơ Đồ Thực Thể Mở Rộng Client SQLite `v2` (`erDiagram`)

```mermaid
erDiagram
    conversations ||--o{ e2ee_sender_keys : "group_sender_keys"

    e2ee_sessions {
        text peer_user_id PK
        text peer_device_id PK
        text session_id
        blob root_key_blob
        blob send_chain_key_blob
        blob recv_chain_key_blob
        integer send_msg_num
        integer recv_msg_num
        text state
        integer updated_at_ms
    }

    e2ee_peer_identities {
        text peer_user_id PK
        text peer_device_id PK
        blob identity_sign_pub
        blob identity_dh_pub
        integer identity_key_version
        text safety_number_60
        text trust_status
        integer verified_at_ms
    }

    e2ee_sender_keys {
        text conversation_id PK
        text sender_user_id PK
        text sender_device_id PK
        integer key_generation PK
        integer sframe_epoch
        blob chain_key_blob
        blob signing_pub_blob
        integer iteration
        integer is_own_key
    }

    network_heartbeat_profiles {
        text network_fingerprint_hash PK
        text transport_preference
        integer min_interval_secs
        integer max_interval_secs
        integer current_interval_secs
        integer consecutive_successes
        integer consecutive_failures
        integer updated_at_ms
    }

    backup_transfer_state {
        text session_id PK
        text direction
        text peer_sas_code
        integer chunk_size_bytes
        integer total_chunks
        integer completed_chunks
        integer last_acked_chunk_idx
        text status
        integer updated_at_ms
    }
```

#### Đặc Tả DDL Đầy Đủ — `MIGRATION_V2_SQL` (`PRAGMA user_version = 2`)

```sql
-- =============================================================================
-- CLIENT SQLITE SCHEMA v2 (PRAGMA user_version = 2 — GĐ4 E2EE, SMART HEARTBEAT & BACKUP/LAN)
-- Chạy tự động sau v1 trong BEGIN IMMEDIATE; toàn bộ DB bảo vệ bởi Pure-Rust Encrypting VFS
-- =============================================================================

-- Mở rộng không phá hủy trên `conversations` & `messages` (giữ nguyên toàn bộ index & FTS5 trigger v1)
ALTER TABLE conversations
    ADD COLUMN e2ee_enabled INTEGER NOT NULL DEFAULT 0 CHECK (e2ee_enabled IN (0, 1));
ALTER TABLE conversations
    ADD COLUMN sframe_epoch INTEGER NOT NULL DEFAULT 1 CHECK (sframe_epoch >= 1);

ALTER TABLE messages
    ADD COLUMN is_e2ee INTEGER NOT NULL DEFAULT 0 CHECK (is_e2ee IN (0, 1));
ALTER TABLE messages
    ADD COLUMN e2ee_state TEXT NOT NULL DEFAULT 'PLAINTEXT'
        CHECK (e2ee_state IN ('PLAINTEXT', 'DECRYPTED', 'DECRYPTION_DESYNC', 'PENDING_KEY'));
-- Ghi chú FTS5: Tin đã giải mã (`DECRYPTED`) ghi văn bản vào `body_text` để FTS5 `vi_norm` tìm kiếm tức thì
-- bên trong SQLite đã mã hóa trang 4096B (encrypted_vfs.rs); tin bị `DECRYPTION_DESYNC` giữ `body_text = NULL`
-- nên trigger FTS5 tự bỏ qua, tuyệt đối không đánh chỉ mục bản mã hay ký tự rác!

-- 1. Trạng thái phiên Double Ratchet 1-1 cục bộ (X3DH + Double Ratchet, US-033)
CREATE TABLE IF NOT EXISTS e2ee_sessions (
    peer_user_id           TEXT NOT NULL,
    peer_device_id         TEXT NOT NULL,
    session_id             TEXT NOT NULL,
    root_key_blob          BLOB NOT NULL,       -- 32-byte Root Key
    send_chain_key_blob    BLOB,                -- 32-byte Sending Chain Key
    recv_chain_key_blob    BLOB,                -- 32-byte Receiving Chain Key
    send_ratchet_priv_blob BLOB,                -- 32-byte X25519 DH Ratchet Private Key
    recv_ratchet_pub_blob  BLOB,                -- 32-byte X25519 DH Ratchet Public Key
    send_msg_num           INTEGER NOT NULL DEFAULT 0 CHECK (send_msg_num >= 0),
    recv_msg_num           INTEGER NOT NULL DEFAULT 0 CHECK (recv_msg_num >= 0),
    prev_send_chain_len    INTEGER NOT NULL DEFAULT 0 CHECK (prev_send_chain_len >= 0),
    skipped_keys_json      TEXT NOT NULL DEFAULT '{}', -- Bounded tối đa 256 message keys lỡ thứ tự
    state                  TEXT NOT NULL DEFAULT 'ACTIVE'
        CHECK (state IN ('ACTIVE', 'DESYNCED', 'REKEYING')),
    updated_at_ms          INTEGER NOT NULL,
    PRIMARY KEY (peer_user_id, peer_device_id)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_e2ee_sessions_state
    ON e2ee_sessions (state, updated_at_ms DESC);

-- 2. Định danh E2EE đối tác, Safety Number 60 chữ số & Cảnh báo Key Change (US-033 AC#1, AC#3)
CREATE TABLE IF NOT EXISTS e2ee_peer_identities (
    peer_user_id          TEXT NOT NULL,
    peer_device_id        TEXT NOT NULL,
    identity_sign_pub     BLOB NOT NULL,        -- 32-byte Ed25519
    identity_dh_pub       BLOB NOT NULL,        -- 32-byte X25519
    identity_key_version  INTEGER NOT NULL DEFAULT 1 CHECK (identity_key_version >= 1),
    safety_number_60      TEXT NOT NULL,        -- 60 chữ số chuẩn đối chiếu
    trust_status          TEXT NOT NULL DEFAULT 'TOFU'
        CHECK (trust_status IN ('TOFU', 'VERIFIED', 'KEY_CHANGED_UNACKED')),
    first_seen_at_ms      INTEGER NOT NULL,
    verified_at_ms        INTEGER,
    key_changed_at_ms     INTEGER,
    PRIMARY KEY (peer_user_id, peer_device_id)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_e2ee_peer_identities_user
    ON e2ee_peer_identities (peer_user_id, trust_status);

-- 3. Khóa Sender Keys cho Nhóm E2EE & SFrame SFU (US-033 AC#1)
CREATE TABLE IF NOT EXISTS e2ee_sender_keys (
    conversation_id    TEXT NOT NULL,
    sender_user_id     TEXT NOT NULL,
    sender_device_id   TEXT NOT NULL,
    key_generation     INTEGER NOT NULL CHECK (key_generation >= 1),
    sframe_epoch       INTEGER NOT NULL DEFAULT 1 CHECK (sframe_epoch >= 1),
    chain_key_blob     BLOB NOT NULL,           -- 32-byte Symmetric Chain Key
    signing_pub_blob   BLOB NOT NULL,           -- 32-byte Ed25519 verifying key
    signing_priv_blob  BLOB,                    -- Chỉ khác NULL khi `is_own_key = 1`
    iteration          INTEGER NOT NULL DEFAULT 0 CHECK (iteration >= 0),
    is_own_key         INTEGER NOT NULL DEFAULT 0 CHECK (is_own_key IN (0, 1)),
    updated_at_ms      INTEGER NOT NULL,
    PRIMARY KEY (conversation_id, sender_user_id, sender_device_id, key_generation),
    FOREIGN KEY (conversation_id) REFERENCES conversations (id) ON DELETE CASCADE
) WITHOUT ROWID;

-- 4. Hồ sơ NAT Timeout Tự học cho Smart Heartbeat mô hình WeChat Mars (US-045 AC#2-3)
-- Không lưu tên SSID / BSSID thô: chỉ lưu `network_fingerprint_hash` (SHA-256 salted)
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

-- 5. Trạng thái Checkpoint Backup AEAD & LAN QR Resumable Transfer (US-032 AC#2-3)
-- Cho phép nối lại chính xác từ `last_acked_chunk_idx + 1` (vd tại mốc 60%) hoặc rollback sạch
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
```
