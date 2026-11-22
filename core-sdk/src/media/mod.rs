//! Media pipeline: 2-way Image Bomb guard and HTTP/2 disk-streaming transfer.

pub mod image_guard;
pub mod transfer;

pub use image_guard::{
    GeneratedThumbnail, ImageDimensions, ImageGuardScope, ImageTransferDirection,
    MAX_AVATAR_FILE_BYTES, MAX_IMAGE_HEIGHT, MAX_IMAGE_WIDTH, MAX_MEDIA_FILE_BYTES,
    MAX_THUMBNAIL_BYTES, MAX_THUMBNAIL_HEIGHT, MAX_THUMBNAIL_WIDTH, generate_safe_thumbnail,
    generate_safe_thumbnail_async, is_raster_image_extension, is_raster_image_mime,
    validate_image_dimensions, validate_image_dimensions_async,
};
pub use transfer::{
    MEDIA_CONNECT_TIMEOUT, MEDIA_STREAM_TIMEOUT, MediaTransferService, STREAM_CHUNK_BYTES,
    UploadMediaParams, UploadedMediaResult, compute_file_sha256_streaming,
};
