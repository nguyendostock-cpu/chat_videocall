//! Media pipeline: 2-way Image Bomb guard, EXIF/Orientation sanitizer, and HTTP/2 disk-streaming transfer.

mod container_strip;
pub mod decrypted_guard;
pub mod e2ee_stream;
pub mod exif_sanitize;
mod gif_strip;
pub mod image_guard;
pub mod transfer;

pub use decrypted_guard::{
    contains_dangerous_magic_or_markup, validate_decrypted_file_async, validate_decrypted_header,
};
pub use e2ee_stream::{
    AEAD_MAX_OVERHEAD_BYTES, AEAD_THUMB_MAX_OVERHEAD_BYTES, CME1_CHUNK_PLAIN_CAP, CME1_HEADER_LEN,
    CME1_KEY_LEN, CME1_MAGIC, CME1_NONCE_PREFIX_LEN, DecryptedStreamResult, EncryptedStreamResult,
    decrypt_file_streaming, decrypt_file_streaming_async, encrypt_file_streaming,
    encrypt_file_streaming_async, generate_e2ee_media_key_and_nonce,
};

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
    StageOutboundMediaParams, StagedMediaArtifact, UploadMediaParams, UploadStagedE2eeMediaParams,
    UploadStagedMediaParams, UploadedE2eeMediaResult, UploadedMediaResult,
    compute_file_sha256_streaming,
};
