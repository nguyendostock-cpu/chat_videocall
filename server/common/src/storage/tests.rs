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
        public_endpoint: None,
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
        public_endpoint: None,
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
    let expected_sha = "0".repeat(64);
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
            .any(|(k, v)| k == "x-amz-content-sha256" && v == &expected_sha)
    );
}

#[tokio::test]
async fn s3_presign_put_normalizes_hex_and_only_falls_back_on_unsigned_payload() {
    // Arrange
    let storage = S3PresignedStorage::new(&S3StorageConfig {
        endpoint: "http://127.0.0.1:9000".to_owned(),
        public_endpoint: None,
        region: "auto".to_owned(),
        bucket: "chat-media".to_owned(),
        access_key_id: Redacted::new("key".to_owned()),
        secret_access_key: Redacted::new("secret".to_owned()),
        path_style: true,
    })
    .expect("s3 storage init");
    let upper_hex = "AbCd".repeat(16);
    let lower_hex = upper_hex.to_ascii_lowercase();

    // Act
    let upper_upload = storage
        .presign_put(&PresignedUploadRequest {
            object_key: "msg/2026-11-27/img.png".to_owned(),
            content_length: 2048,
            sha256_hex: upper_hex,
            expires_in_secs: 300,
        })
        .await
        .expect("presign_put with uppercase hex");
    let unsigned_upload = storage
        .presign_put(&PresignedUploadRequest {
            object_key: "msg/2026-11-27/img_thumb".to_owned(),
            content_length: 512,
            sha256_hex: "UNSIGNED-PAYLOAD".to_owned(),
            expires_in_secs: 300,
        })
        .await
        .expect("presign_put with UNSIGNED-PAYLOAD");

    // Assert
    assert!(
        upper_upload
            .required_headers
            .iter()
            .any(|(k, v)| k == "x-amz-content-sha256" && v == &lower_hex)
    );
    assert!(
        unsigned_upload
            .required_headers
            .iter()
            .any(|(k, v)| k == "x-amz-content-sha256" && v == "UNSIGNED-PAYLOAD")
    );
    assert_ne!(upper_upload.url, unsigned_upload.url);
}

#[tokio::test]
async fn s3_presign_put_rejects_malformed_sha256_hex() {
    // Arrange
    let storage = S3PresignedStorage::new(&S3StorageConfig {
        endpoint: "http://127.0.0.1:9000".to_owned(),
        public_endpoint: None,
        region: "auto".to_owned(),
        bucket: "chat-media".to_owned(),
        access_key_id: Redacted::new("key".to_owned()),
        secret_access_key: Redacted::new("secret".to_owned()),
        path_style: true,
    })
    .expect("s3 storage init");

    // Act & Assert
    for invalid in [
        "",
        "abcd",
        &"g".repeat(64),
        "unsigned-payload",
        "not-a-hash",
    ] {
        let res = storage
            .presign_put(&PresignedUploadRequest {
                object_key: "msg/2026-11-27/bad.bin".to_owned(),
                content_length: 64,
                sha256_hex: invalid.to_owned(),
                expires_in_secs: 300,
            })
            .await;
        assert!(
            matches!(res, Err(AppError::InvalidInput { .. })),
            "expected InvalidInput for sha256_hex={invalid:?}"
        );
    }
}

#[tokio::test]
async fn s3_presign_uses_public_endpoint_for_sigv4_put_and_get() {
    // Arrange
    let storage = S3PresignedStorage::new(&S3StorageConfig {
        endpoint: "http://127.0.0.1:9000".to_owned(),
        public_endpoint: Some("http://192.168.1.50:9000".to_owned()),
        region: "us-east-1".to_owned(),
        bucket: "chat-media".to_owned(),
        access_key_id: Redacted::new("minioadmin".to_owned()),
        secret_access_key: Redacted::new("minioadmin".to_owned()),
        path_style: true,
    })
    .expect("s3 storage init with public endpoint");

    // Act
    let upload = storage
        .presign_put(&PresignedUploadRequest {
            object_key: "msg/2026-11-26/photo.png".to_owned(),
            content_length: 2048,
            sha256_hex: "a".repeat(64),
            expires_in_secs: 300,
        })
        .await
        .expect("presign_put");
    let download_url = storage
        .presign_get(&PresignedDownloadRequest {
            object_key: "msg/2026-11-26/photo.png".to_owned(),
            file_name: "photo.png".to_owned(),
            content_type: "image/png".to_owned(),
            allow_inline: true,
            expires_in_secs: 300,
        })
        .await
        .expect("presign_get");

    // Assert
    assert!(upload.url.starts_with("http://192.168.1.50:9000/"));
    assert!(!upload.url.contains("127.0.0.1:9000"));
    assert!(upload.url.contains("X-Amz-Signature="));
    assert!(download_url.starts_with("http://192.168.1.50:9000/"));
    assert!(!download_url.contains("127.0.0.1:9000"));
    assert!(download_url.contains("X-Amz-Signature="));
}

#[tokio::test]
async fn s3_presign_falls_back_to_internal_endpoint_when_public_endpoint_absent() {
    // Arrange
    let storage = S3PresignedStorage::new(&S3StorageConfig {
        endpoint: "http://127.0.0.1:9000".to_owned(),
        public_endpoint: None,
        region: "us-east-1".to_owned(),
        bucket: "chat-media".to_owned(),
        access_key_id: Redacted::new("minioadmin".to_owned()),
        secret_access_key: Redacted::new("minioadmin".to_owned()),
        path_style: true,
    })
    .expect("s3 storage init without public endpoint");

    // Act
    let upload = storage
        .presign_put(&PresignedUploadRequest {
            object_key: "msg/2026-11-26/fallback.bin".to_owned(),
            content_length: 512,
            sha256_hex: "b".repeat(64),
            expires_in_secs: 300,
        })
        .await
        .expect("presign_put");
    let download_url = storage
        .presign_get(&PresignedDownloadRequest {
            object_key: "msg/2026-11-26/fallback.bin".to_owned(),
            file_name: "fallback.bin".to_owned(),
            content_type: "application/octet-stream".to_owned(),
            allow_inline: false,
            expires_in_secs: 300,
        })
        .await
        .expect("presign_get");

    // Assert
    assert!(upload.url.starts_with("http://127.0.0.1:9000/"));
    assert!(upload.url.contains("X-Amz-Signature="));
    assert!(download_url.starts_with("http://127.0.0.1:9000/"));
    assert!(download_url.contains("X-Amz-Signature="));
}

#[test]
fn s3_new_rejects_invalid_public_endpoint_url() {
    // Arrange
    let config = S3StorageConfig {
        endpoint: "http://127.0.0.1:9000".to_owned(),
        public_endpoint: Some("not a valid url".to_owned()),
        region: "us-east-1".to_owned(),
        bucket: "chat-media".to_owned(),
        access_key_id: Redacted::new("minioadmin".to_owned()),
        secret_access_key: Redacted::new("minioadmin".to_owned()),
        path_style: true,
    };

    // Act
    let result = S3PresignedStorage::new(&config);

    // Assert
    assert!(matches!(result, Err(AppError::InvalidInput { .. })));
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

#[test]
fn s3_sigv4_real_sha256_signs_payload_digest_distinct_from_unsigned() {
    use chrono::TimeZone as _;
    use rusty_s3::{Bucket, Credentials, UrlStyle};

    let bucket = Bucket::new(
        "http://192.168.100.22:9000".parse().expect("url"),
        UrlStyle::Path,
        "chat-media",
        "us-east-1",
    )
    .expect("bucket");
    let creds = Credentials::new("minioadmin", "CHANGE_ME_MINIO_SECRET");
    let fixed_now = chrono::Utc
        .with_ymd_and_hms(2026, 11, 27, 12, 0, 0)
        .single()
        .expect("timestamp");
    let real_sha = "89a7e6eabbc4c9477277ec9b246c6417dc352e69418bf3ef4d75e9c19bbbedd6";

    let signed_url = super::s3_sigv4::presign_put_url(
        &bucket,
        &creds,
        "msg/2026-11-27/obj-1",
        10,
        real_sha,
        300,
        fixed_now,
    )
    .expect("sign real sha256");
    let unsigned_url = super::s3_sigv4::presign_put_url(
        &bucket,
        &creds,
        "msg/2026-11-27/obj-1",
        10,
        "UNSIGNED-PAYLOAD",
        300,
        fixed_now,
    )
    .expect("sign unsigned");

    assert_ne!(signed_url, unsigned_url);
    assert!(signed_url.contains("X-Amz-Date=20261127T120000Z"));
    assert!(
        signed_url.contains("X-Amz-SignedHeaders=content-length%3Bhost%3Bx-amz-content-sha256")
    );
}

#[test]
fn s3_sigv4_unsigned_payload_matches_rusty_s3_canonical_vector() {
    use chrono::TimeZone as _;
    use rusty_s3::{Bucket, Credentials, UrlStyle};

    let bucket = Bucket::new(
        "http://192.168.100.22:9000".parse().expect("url"),
        UrlStyle::Path,
        "chat-media",
        "us-east-1",
    )
    .expect("bucket");
    let creds = Credentials::new("minioadmin", "CHANGE_ME_MINIO_SECRET");
    let rusty_now = rusty_s3::signing::sign(
        &"1970-01-01T00:00:00Z".parse().expect("ts"),
        rusty_s3::Method::Put,
        bucket.object_url("msg/2026-11-27/obj-1"),
        creds.key(),
        creds.secret(),
        None,
        bucket.region(),
        300,
        std::iter::empty(),
        [
            ("content-length", "10"),
            ("x-amz-content-sha256", "UNSIGNED-PAYLOAD"),
        ]
        .into_iter(),
    );
    let fixed_epoch = chrono::Utc
        .with_ymd_and_hms(1970, 1, 1, 0, 0, 0)
        .single()
        .expect("epoch");
    let ours_epoch_unsigned = super::s3_sigv4::presign_put_url(
        &bucket,
        &creds,
        "msg/2026-11-27/obj-1",
        10,
        "UNSIGNED-PAYLOAD",
        300,
        fixed_epoch,
    )
    .expect("sign epoch unsigned");

    assert_eq!(ours_epoch_unsigned, rusty_now.as_str());
}
