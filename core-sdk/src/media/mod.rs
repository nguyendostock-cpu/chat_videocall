//! Media pipeline: 2-way Image Bomb guard, EXIF/Orientation sanitizer, and HTTP/2 disk-streaming transfer.

mod container_strip;
pub mod exif_sanitize;
mod gif_strip;
pub mod image_guard;
pub mod transfer;

pub use exif_sanitize::{
    MAX_STANDARD_IMAGE_EDGE, STANDARD_JPEG_QUALITY, SanitizedImageOutput, apply_exif_orientation,
    parse_tiff_orientation, read_file_exif_orientation, sanitize_image_file,
    sanitize_image_file_async, strip_container_metadata_bytes,
};
pub use image_guard::{
    GeneratedThumbnail, ImageDimensions, ImageGuardScope, ImageTransferDirection,
    MAX_AVATAR_FILE_BYTES, MAX_IMAGE_HEIGHT, MAX_IMAGE_WIDTH, MAX_MEDIA_FILE_BYTES,
    MAX_THUMBNAIL_BYTES, MAX_THUMBNAIL_HEIGHT, MAX_THUMBNAIL_WIDTH, generate_safe_thumbnail,
    generate_safe_thumbnail_async, is_gif_extension, is_gif_file, is_gif_mime,
    is_raster_image_extension, is_raster_image_mime, parse_gif_header_dimensions,
    validate_image_dimensions, validate_image_dimensions_async,
};
pub use transfer::{
    MEDIA_CONNECT_TIMEOUT, MEDIA_STREAM_TIMEOUT, MediaTransferService, STREAM_CHUNK_BYTES,
    StageOutboundMediaParams, StagedMediaArtifact, UploadMediaParams, UploadStagedMediaParams,
    UploadedMediaResult, compute_file_sha256_streaming,
};
