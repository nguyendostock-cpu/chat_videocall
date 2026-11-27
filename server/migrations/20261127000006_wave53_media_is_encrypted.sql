-- =============================================================================
-- WAVE 5.3 MIGRATION: E2EE STREAMING MEDIA (`is_encrypted`) & AEAD OVERHEAD CAP
-- Tệp: server/migrations/20261127000006_wave53_media_is_encrypted.sql
-- Chuẩn: Expand-and-Contract Zero-Rewrite (PG18.7, 100% tương thích ngược)
-- Căn cứ: docs/03-system-design/media-attachment-review.md §2.4.3 (`ATT-05`, `HRK-W51-04`)
-- =============================================================================

-- PostgreSQL 11+: ADD COLUMN NOT NULL DEFAULT FALSE chỉ cập nhật catalog (< 5 ms, 0 table rewrite)
ALTER TABLE media_objects
    ADD COLUMN IF NOT EXISTS is_encrypted BOOLEAN NOT NULL DEFAULT FALSE;

ALTER TABLE media_objects
    ADD CONSTRAINT chk_media_objects_encrypted_scope
    CHECK (NOT is_encrypted OR usage_scope = 'MESSAGE') NOT VALID;

ALTER TABLE media_objects
    VALIDATE CONSTRAINT chk_media_objects_encrypted_scope;

-- Cập nhật trần dung lượng: 26_214_400 + 16_384 = 26_230_784 khi is_encrypted = TRUE
ALTER TABLE media_objects
    DROP CONSTRAINT IF EXISTS chk_media_objects_size;

ALTER TABLE media_objects
    ADD CONSTRAINT chk_media_objects_size
    CHECK (
        declared_size_bytes > 0
        AND declared_size_bytes <= (CASE WHEN is_encrypted THEN 26230784 ELSE 26214400 END)
        AND (
            actual_size_bytes IS NULL
            OR (
                actual_size_bytes > 0
                AND actual_size_bytes <= (CASE WHEN is_encrypted THEN 26230784 ELSE 26214400 END)
            )
        )
    ) NOT VALID;

ALTER TABLE media_objects
    VALIDATE CONSTRAINT chk_media_objects_size;

-- =============================================================================
-- ROLLBACK (Thủ công nếu cần hạ cấp khẩn cấp):
--   ALTER TABLE media_objects DROP CONSTRAINT IF EXISTS chk_media_objects_size;
--   ALTER TABLE media_objects
--       ADD CONSTRAINT chk_media_objects_size
--       CHECK (
--           declared_size_bytes > 0 AND declared_size_bytes <= 26214400 AND
--           (actual_size_bytes IS NULL OR (actual_size_bytes > 0 AND actual_size_bytes <= 26214400))
--       );
--   ALTER TABLE media_objects DROP CONSTRAINT IF EXISTS chk_media_objects_encrypted_scope;
--   ALTER TABLE media_objects DROP COLUMN IF EXISTS is_encrypted;
-- =============================================================================
