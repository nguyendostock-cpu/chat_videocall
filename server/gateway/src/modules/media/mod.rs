//! S3/R2 Presigned URL & `LocalFsStorage` streaming media module (`WP-06`, `US-012`, `G1-D2`, `HRK-G2-01`).

mod domain;
mod handlers;
mod magic_bytes;
mod repo;
mod types;

pub use domain::{build_media_object_keys, parse_single_byte_range};
pub use handlers::{
    MediaState, complete_upload, download_stream, get_download_url, presign_upload, router,
    upload_stream,
};
pub use magic_bytes::{validate_main_magic_bytes, validate_thumbnail_magic_bytes};
pub use repo::{
    InMemoryMediaRepository, MediaRepository, PgMediaRepository, SQL_REFUND_DAILY_MEDIA_QUOTA,
    SQL_RESERVE_DAILY_MEDIA_QUOTA,
};
pub use types::{
    AEAD_MAX_OVERHEAD_BYTES, AEAD_THUMB_MAX_OVERHEAD_BYTES, CompleteUploadResponse,
    DownloadUrlResponse, LOCAL_STREAM_CHUNK_BYTES, MAGIC_BYTES_RANGE_END, MAX_AVATAR_BYTES,
    MAX_IMAGE_DIMENSION, MAX_LOCAL_DISK_USAGE_PCT, MAX_THUMBNAIL_BYTES, MediaKindDto,
    MediaObjectRecord, MediaUsageScope, NewMediaObject, PresignUploadRequest,
    PresignUploadResponse, StreamPartQuery,
};

#[cfg(test)]
mod tests;
