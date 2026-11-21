-- =============================================================================
-- TẦNG 3: BẢNG TIN NHẮN PHÂN VÙNG THEO NGÀY (TTL 14 NGÀY) & BẢNG IDEMPOTENCY
-- Căn cứ: docs/03-system-design/database-design.md §1.4 (PostgreSQL 18.7)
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

-- Khởi tạo sẵn phân vùng ngày (hôm qua -> +7 ngày UTC) để sẵn sàng nhận ghi ngay sau migration
DO $$
DECLARE
    base_day  TIMESTAMPTZ := date_trunc('day', NOW() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC';
    d_start   TIMESTAMPTZ;
    d_end     TIMESTAMPTZ;
    part_name TEXT;
    offset_d  INT;
BEGIN
    FOR offset_d IN -1..7 LOOP
        d_start := base_day + make_interval(days => offset_d);
        d_end := base_day + make_interval(days => offset_d + 1);
        part_name := 'messages_' || to_char(d_start AT TIME ZONE 'UTC', 'YYYY_MM_DD');
        EXECUTE format(
            'CREATE TABLE IF NOT EXISTS %I PARTITION OF messages FOR VALUES FROM (%L) TO (%L)',
            part_name,
            d_start,
            d_end
        );
    END LOOP;
END $$;
