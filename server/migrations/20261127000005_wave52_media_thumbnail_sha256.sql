-- =============================================================================
-- WAVE 5.2 MIGRATION: END-TO-END SHA-256 INTEGRITY CHO MEDIA THUMBNAIL (`ATT-11`)
--                     & PRESIGN IDEMPOTENCY KEY (`MAJ-W52-04`)
-- Tệp: server/migrations/20261127000005_wave52_media_thumbnail_sha256.sql
-- Chuẩn: Expand-and-Contract Zero-Rewrite (PG18.7, 100% tương thích ngược)
-- Căn cứ: docs/03-system-design/media-attachment-review.md §2.4 & §4
-- =============================================================================

-- PostgreSQL 11+: ADD COLUMN NULLABLE chỉ cập nhật catalog (< 5 ms, 0 table rewrite)
ALTER TABLE media_objects
    ADD COLUMN IF NOT EXISTS thumbnail_sha256_hex CHAR(64);

ALTER TABLE media_objects
    ADD CONSTRAINT chk_media_objects_thumb_sha256
    CHECK (
        thumbnail_sha256_hex IS NULL
        OR thumbnail_sha256_hex ~ '^[0-9a-f]{64}$'
    ) NOT VALID;

ALTER TABLE media_objects
    VALIDATE CONSTRAINT chk_media_objects_thumb_sha256;

ALTER TABLE media_objects
    ADD COLUMN IF NOT EXISTS idempotency_key VARCHAR(128);

ALTER TABLE media_objects
    ADD CONSTRAINT chk_media_objects_idempotency_key
    CHECK (
        idempotency_key IS NULL
        OR (char_length(idempotency_key) BETWEEN 1 AND 128)
    ) NOT VALID;

ALTER TABLE media_objects
    VALIDATE CONSTRAINT chk_media_objects_idempotency_key;

CREATE UNIQUE INDEX IF NOT EXISTS uq_media_objects_uploader_idempotency
    ON media_objects (uploader_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

-- =============================================================================
-- ROLLBACK (Thủ công nếu cần hạ cấp khẩn cấp):
--   DROP INDEX IF EXISTS uq_media_objects_uploader_idempotency;
--   ALTER TABLE media_objects DROP CONSTRAINT IF EXISTS chk_media_objects_idempotency_key;
--   ALTER TABLE media_objects DROP COLUMN IF EXISTS idempotency_key;
--   ALTER TABLE media_objects DROP CONSTRAINT IF EXISTS chk_media_objects_thumb_sha256;
--   ALTER TABLE media_objects DROP COLUMN IF EXISTS thumbnail_sha256_hex;
-- =============================================================================
