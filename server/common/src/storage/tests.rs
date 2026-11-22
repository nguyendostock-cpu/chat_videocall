use tempfile::tempdir;

use super::{
    DEFAULT_PRESIGN_TTL_SECS, LocalFsStorage, ObjectStorage, PresignedDownloadRequest,
    PresignedUploadRequest, S3PresignedStorage, S3StorageConfig, StorageBackendKind,
    build_content_disposition,
};
use crate::error::AppError;
use crate::security::Redacted;

#[tokio::test]
async fn s3_presign_get_signs_only_sigv4_compliant_response_params() {
    // Arrange
    let storage = S3PresignedStorage::new(&S3StorageConfig {
        endpoint: "http://127.0.0.1:9000".to_owned(),
        region: "us-east-1".to_owned(),
        bucket: "chat-media".to_owned(),
        access_key_id: Redacted::new("minioadmin".to_owned()),
        secret_access_key: Redacted::new("minioadmin".to_owned()),
        path_style: true,
    })
    .expect("s3 storage init");

    // Act
    let url = storage
        .presign_get(&PresignedDownloadRequest {
            object_key: "msg/2026-11-22/abc.png".to_owned(),
            file_name: "photo.png".to_owned(),
            content_type: "image/png".to_owned(),
            allow_inline: true,
            expires_in_secs: DEFAULT_PRESIGN_TTL_SECS,
        })
        .await
        .expect("presign_get");

    // Assert
    assert_eq!(storage.backend_kind(), StorageBackendKind::S3R2);
    assert!(url.contains("response-content-disposition="));
    assert!(url.contains("response-content-type="));
    assert!(url.contains("X-Amz-Signature="));
    assert!(!url.to_ascii_lowercase().contains("x-content-type-options"));
}

#[tokio::test]
async fn s3_presign_put_includes_content_length_and_sha256_headers() {
    // Arrange
    let storage = S3PresignedStorage::new(&S3StorageConfig {
        endpoint: "http://127.0.0.1:9000".to_owned(),
        region: "auto".to_owned(),
        bucket: "chat-media".to_owned(),
        access_key_id: Redacted::new("key".to_owned()),
        secret_access_key: Redacted::new("secret".to_owned()),
        path_style: true,
    })
    .expect("s3 storage init");

    // Act
    let upload = storage
        .presign_put(&PresignedUploadRequest {
            object_key: "msg/2026-11-22/file.bin".to_owned(),
            content_length: 1024,
            sha256_hex: "0".repeat(64),
            expires_in_secs: 300,
        })
        .await
        .expect("presign_put");

    // Assert
    assert!(upload.url.contains("X-Amz-Signature="));
    assert!(
        upload
            .url
            .contains("X-Amz-SignedHeaders=content-length%3Bhost%3Bx-amz-content-sha256")
    );
    assert!(
        upload
            .required_headers
            .iter()
            .any(|(k, v)| k == "Content-Length" && v == "1024")
    );
    assert!(
        upload
            .required_headers
            .iter()
            .any(|(k, v)| k == "x-amz-content-sha256" && v == "UNSIGNED-PAYLOAD")
    );
}

#[test]
fn content_disposition_forces_attachment_for_non_whitelisted_mime() {
    // Arrange & Act
    let html = build_content_disposition("evil\".html", "text/html", true);
    let svg = build_content_disposition("icon.svg", "image/svg+xml", true);
    let png = build_content_disposition("pic.png", "image/png", true);

    // Assert
    assert_eq!(html, "attachment; filename=\"evil.html\"");
    assert_eq!(svg, "attachment; filename=\"icon.svg\"");
    assert_eq!(png, "inline; filename=\"pic.png\"");
}

#[tokio::test]
async fn local_fs_storage_roundtrip_and_path_traversal_defense() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let storage = LocalFsStorage::new(dir.path(), "https://chat.local");
    let key = "msg/2026-11-22/sample.bin";
    storage
        .write_bytes(key, b"0123456789abcdef")
        .await
        .expect("write");

    // Act
    let head = storage
        .head_object(key)
        .await
        .expect("head")
        .expect("exists");
    let first_8 = storage.read_range(key, 0, 7).await.expect("range");
    storage
        .delete_objects(&[key.to_owned()])
        .await
        .expect("delete");
    let after_delete = storage.head_object(key).await.expect("head after delete");
    let traversal = storage.head_object("../escape.txt").await;

    // Assert
    assert_eq!(storage.backend_kind(), StorageBackendKind::LocalFs);
    assert_eq!(head.content_length, 16);
    assert_eq!(first_8, b"01234567");
    assert!(after_delete.is_none());
    assert!(matches!(traversal, Err(AppError::InvalidInput { .. })));
}
