-- =============================================================================
-- TẦNG 2: BẢNG BẢO LƯU TRUNG HẠN (90-180 NGÀY — TÁCH KHỎI TTL 7-30 NGÀY)
-- Căn cứ: docs/03-system-design/database-design.md §1.4 (PostgreSQL 18.7)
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

-- Tối ưu đồng bộ Tombstone theo khóa tăng dần `id` (`last_tombstone_id`), chống bỏ sót 100% do MVCC (HRK-G2-02)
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

-- Khởi tạo sẵn phân vùng tháng hiện tại + 2 tháng kế tiếp (UTC) để sẵn sàng nhận ghi ngay sau migration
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
        part_name := 'audit_logs_' || to_char(m_start AT TIME ZONE 'UTC', 'YYYY_MM');
        EXECUTE format(
            'CREATE TABLE IF NOT EXISTS %I PARTITION OF audit_logs FOR VALUES FROM (%L) TO (%L)',
            part_name,
            m_start,
            m_end
        );
    END LOOP;
END $$;
