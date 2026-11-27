-- =============================================================================
-- WAVE 5.2 MIGRATION: END-TO-END SHA-256 INTEGRITY CHO MEDIA THUMBNAIL (`ATT-11`)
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

-- =============================================================================
-- ROLLBACK (Thủ công nếu cần hạ cấp khẩn cấp):
--   ALTER TABLE media_objects DROP CONSTRAINT IF EXISTS chk_media_objects_thumb_sha256;
--   ALTER TABLE media_objects DROP COLUMN IF EXISTS thumbnail_sha256_hex;
-- =============================================================================
