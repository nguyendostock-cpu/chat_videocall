//! Unit tests for Wave 5.3 M3 E2EE streaming media (`is_encrypted`, AEAD overhead bounds, headers).

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{TimeZone, Utc};
use serde_json::json;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::config::{MAX_ATTACHMENT_BYTES, RuntimeConfig, RuntimeConfigStore};
use chat_common::error::ErrorCode;
use chat_common::security::{Ed25519JwtCodec, Redacted};
use chat_common::storage::{
    ObjectStorage as _, S3PresignedStorage, S3StorageConfig, StorageBackendKind,
};
use chat_sync_engine::ttl_gc::NoopDiskUsageProbe;

use crate::circuit_breaker::{CircuitBreaker, CircuitBreakerConfig, ExternalService};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::session::MokaSessionRevocationCache;

use super::super::{
    AEAD_MAX_OVERHEAD_BYTES, AEAD_THUMB_MAX_OVERHEAD_BYTES, InMemoryMediaRepository,
    MAX_THUMBNAIL_BYTES, MediaKindDto, MediaRepository as _, MediaState, MediaUsageScope,
    NewMediaObject, router,
};
use super::fixtures::{
    TestResult, TestState, build_local_harness, count_part_files, issue_token, send_authed,
    send_authed_with_headers, sha256_hex,
};

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn encrypted_media_max_aead_boundary_upload_complete_and_stream_download_succeeds()
-> TestResult {
    // Arrange: exact AEAD upper boundaries with random-like ciphertext (no magic header)
    let harness = build_local_harness()?;
    let (uploader, peer, conv_id) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, uploader, "OWNER").await;
    harness.repo.add_member(conv_id, peer, "MEMBER").await;
    let uploader_jwt = issue_token(&harness.jwt, &harness.clock, uploader)?;
    let peer_jwt = issue_token(&harness.jwt, &harness.clock, peer)?;

    let main_cap = usize::try_from(MAX_ATTACHMENT_BYTES + AEAD_MAX_OVERHEAD_BYTES)?;
    let thumb_cap = usize::try_from(MAX_THUMBNAIL_BYTES + AEAD_THUMB_MAX_OVERHEAD_BYTES)?;
    let main_cipher = make_pseudo_ciphertext(main_cap, 0xA5);
    let thumb_cipher = make_pseudo_ciphertext(thumb_cap, 0x5C);
    let main_sha = sha256_hex(&main_cipher);
    let thumb_sha = sha256_hex(&thumb_cipher);

    // Act 1: Presign with is_encrypted = true at exact upper boundary
    let (pre_st, pre_json) = send_authed(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &uploader_jwt,
        Some(json!({
            "usage_scope": "MESSAGE",
            "conversation_id": conv_id,
            "file_name": "secret-photo.png",
            "declared_size_bytes": main_cap,
            "media_kind": "IMAGE",
            "sha256_hex": main_sha,
            "has_thumbnail": true,
            "thumbnail_size_bytes": thumb_cap,
            "thumbnail_sha256_hex": thumb_sha,
            "is_encrypted": true
        })),
    )
    .await?;
    assert_eq!(pre_st, StatusCode::CREATED);
    let media_id = Uuid::parse_str(
        pre_json["media_id"]
            .as_str()
            .ok_or_else(|| "missing media_id".to_owned())?,
    )?;

    // Act 2: PUT both main and thumbnail via LocalFs upload-stream
    put_stream_part(
        &harness.app,
        &uploader_jwt,
        &format!("/api/v1/media/{media_id}/upload-stream"),
        main_cipher,
        &main_sha,
    )
    .await?;
    put_stream_part(
        &harness.app,
        &uploader_jwt,
        &format!("/api/v1/media/{media_id}/upload-stream?part=thumbnail"),
        thumb_cipher,
        &thumb_sha,
    )
    .await?;

    // Act 3: Complete upload -> skips Magic Bytes, returns application/octet-stream
    let (comp_st, comp_json) = send_authed(
        &harness.app,
        Method::POST,
        &format!("/api/v1/media/{media_id}/complete"),
        &uploader_jwt,
        None,
    )
    .await?;

    // Act 4: Download URL and LocalFs stream headers for both main and thumbnail
    let (dl_st, dl_json) = send_authed(
        &harness.app,
        Method::GET,
        &format!("/api/v1/media/{media_id}/download-url"),
        &peer_jwt,
        None,
    )
    .await?;
    assert_encrypted_stream_headers(
        &harness.app,
        &peer_jwt,
        &format!("/api/v1/media/{media_id}/stream"),
    )
    .await?;
    assert_encrypted_stream_headers(
        &harness.app,
        &peer_jwt,
        &format!("/api/v1/media/{media_id}/stream?part=thumbnail"),
    )
    .await?;

    // Assert
    assert_eq!(comp_st, StatusCode::OK);
    assert_eq!(comp_json["detected_mime"], "application/octet-stream");
    assert_eq!(
        comp_json["actual_size_bytes"],
        MAX_ATTACHMENT_BYTES + AEAD_MAX_OVERHEAD_BYTES
    );
    assert_eq!(dl_st, StatusCode::OK);
    assert_eq!(dl_json["is_encrypted"], true);
    assert_eq!(dl_json["detected_mime"], "application/octet-stream");
    assert_eq!(dl_json["file_name"], "encrypted.bin");
    assert_eq!(dl_json["sha256_hex"], main_sha);
    assert_eq!(dl_json["thumbnail_sha256_hex"], thumb_sha);
    assert_eq!(
        harness
            .repo
            .quota_used(uploader, harness.clock.now_utc().date_naive())
            .await,
        u64::try_from(main_cap + thumb_cap)?
    );
    assert_eq!(count_part_files(harness.dir.path())?, 0);
    Ok(())
}

const BOUNDARY_OVERFLOW_CASES: &[(&str, u64, bool, Option<u64>, bool)] = &[
    (
        "encrypted main + 1",
        MAX_ATTACHMENT_BYTES + AEAD_MAX_OVERHEAD_BYTES + 1,
        false,
        None,
        true,
    ),
    (
        "encrypted thumb + 1",
        1_024,
        true,
        Some(MAX_THUMBNAIL_BYTES + AEAD_THUMB_MAX_OVERHEAD_BYTES + 1),
        true,
    ),
    (
        "plaintext main + 1",
        MAX_ATTACHMENT_BYTES + 1,
        false,
        None,
        false,
    ),
    (
        "plaintext thumb + 1",
        1_024,
        true,
        Some(MAX_THUMBNAIL_BYTES + 1),
        false,
    ),
];

#[tokio::test]
async fn encrypted_and_plaintext_size_boundaries_plus_one_return_413() -> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let jwt = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let sha = "a".repeat(64);

    // Act & Assert
    for &(label, main_bytes, has_thumb, thumb_bytes, is_encrypted) in BOUNDARY_OVERFLOW_CASES {
        let payload = json!({
            "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "boundary.bin",
            "declared_size_bytes": main_bytes, "media_kind": "FILE", "sha256_hex": sha,
            "has_thumbnail": has_thumb, "thumbnail_size_bytes": thumb_bytes,
            "is_encrypted": is_encrypted
        });
        let (st, body) = send_authed(
            &harness.app,
            Method::POST,
            "/api/v1/media/presign-upload",
            &jwt,
            Some(payload),
        )
        .await?;
        assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE, "case: {label}");
        assert_eq!(
            body["error_code"],
            ErrorCode::PayloadTooLarge.as_str(),
            "case: {label}"
        );
    }

    assert_eq!(
        harness
            .repo
            .quota_used(user_id, harness.clock.now_utc().date_naive())
            .await,
        0
    );
    Ok(())
}

#[tokio::test]
async fn avatar_with_is_encrypted_true_returns_400_invalid_input() -> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let user_id = Uuid::now_v7();
    let jwt = issue_token(&harness.jwt, &harness.clock, user_id)?;

    // Act
    let (st, body) = send_authed(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &jwt,
        Some(json!({
            "usage_scope": "AVATAR",
            "file_name": "avatar.png",
            "declared_size_bytes": 1_024,
            "media_kind": "IMAGE",
            "sha256_hex": "b".repeat(64),
            "has_thumbnail": false,
            "is_encrypted": true
        })),
    )
    .await?;

    // Assert
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(body["error_code"], ErrorCode::InvalidInput.as_str());
    assert_eq!(
        harness
            .repo
            .quota_used(user_id, harness.clock.now_utc().date_naive())
            .await,
        0
    );
    Ok(())
}

#[tokio::test]
async fn presign_idempotency_key_flipping_is_encrypted_returns_409_conflict() -> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let jwt = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let today = harness.clock.now_utc().date_naive();
    let key = "media-idem-encrypted-flip-001";
    let base = json!({
        "usage_scope": "MESSAGE",
        "conversation_id": conv_id,
        "file_name": "encrypted.bin",
        "declared_size_bytes": 2_048,
        "media_kind": "IMAGE",
        "sha256_hex": "c".repeat(64),
        "has_thumbnail": false,
        "is_encrypted": true
    });

    // Act 1: Initial encrypted presign succeeds (201), exact replay returns 200
    let (st_1, json_1) = send_authed_with_headers(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &jwt,
        &[("Idempotency-Key", key)],
        Some(base.clone()),
    )
    .await?;
    let (st_replay, json_replay) = send_authed_with_headers(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &jwt,
        &[("Idempotency-Key", key)],
        Some(base.clone()),
    )
    .await?;

    // Act 2: Flipping is_encrypted -> false under the same Idempotency-Key returns 409 CONFLICT
    let mut flipped = base;
    flipped["is_encrypted"] = json!(false);
    let (st_conflict, json_conflict) = send_authed_with_headers(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &jwt,
        &[("Idempotency-Key", key)],
        Some(flipped),
    )
    .await?;

    // Assert
    assert_eq!(st_1, StatusCode::CREATED);
    assert_eq!(st_replay, StatusCode::OK);
    assert_eq!(json_replay["media_id"], json_1["media_id"]);
    assert_eq!(st_conflict, StatusCode::CONFLICT);
    assert_eq!(json_conflict["error_code"], ErrorCode::Conflict.as_str());
    assert_eq!(harness.repo.quota_used(user_id, today).await, 2_048);
    Ok(())
}

#[tokio::test]
async fn encrypted_complete_skips_magic_bytes_even_on_elf_svg_prefix() -> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (uploader, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, uploader, "MEMBER").await;
    let jwt = issue_token(&harness.jwt, &harness.clock, uploader)?;
    let weird_main = b"<svg><script>not-real-plaintext</script></svg>";
    let weird_thumb = b"\x7fELF\x02\x01\x01\x00random-cipher-thumb";

    // Act
    let (st_pre, json_pre) = send_authed(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &jwt,
        Some(json!({
            "usage_scope": "MESSAGE",
            "conversation_id": conv_id,
            "file_name": "encrypted.bin",
            "declared_size_bytes": weird_main.len(),
            "media_kind": "IMAGE",
            "sha256_hex": sha256_hex(weird_main),
            "has_thumbnail": true,
            "thumbnail_size_bytes": weird_thumb.len(),
            "thumbnail_sha256_hex": sha256_hex(weird_thumb),
            "is_encrypted": true
        })),
    )
    .await?;
    assert_eq!(st_pre, StatusCode::CREATED);
    let ok_id = Uuid::parse_str(
        json_pre["media_id"]
            .as_str()
            .ok_or_else(|| "missing media_id".to_owned())?,
    )?;
    let rec = harness
        .repo
        .get_media_object(ok_id)
        .await?
        .ok_or_else(|| "missing media record".to_owned())?;
    let thumb_key = rec
        .thumbnail_object_key
        .clone()
        .ok_or_else(|| "missing thumb key".to_owned())?;
    harness
        .local_fs
        .write_bytes(&rec.object_key, weird_main)
        .await?;
    harness
        .local_fs
        .write_bytes(&thumb_key, weird_thumb)
        .await?;
    let (st_ok, json_ok) = send_authed(
        &harness.app,
        Method::POST,
        &format!("/api/v1/media/{ok_id}/complete"),
        &jwt,
        None,
    )
    .await?;

    // Assert
    assert_eq!(st_ok, StatusCode::OK);
    assert_eq!(json_ok["detected_mime"], "application/octet-stream");
    Ok(())
}

#[tokio::test]
async fn encrypted_complete_enforces_exact_size_and_revokes_on_mismatch() -> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (uploader, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, uploader, "MEMBER").await;
    let jwt = issue_token(&harness.jwt, &harness.clock, uploader)?;
    let (st_bad_pre, json_bad_pre) = send_authed(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &jwt,
        Some(json!({
            "usage_scope": "MESSAGE",
            "conversation_id": conv_id,
            "file_name": "encrypted.bin",
            "declared_size_bytes": 128,
            "media_kind": "FILE",
            "sha256_hex": "d".repeat(64),
            "has_thumbnail": false,
            "is_encrypted": true
        })),
    )
    .await?;
    assert_eq!(st_bad_pre, StatusCode::CREATED);
    let bad_id = Uuid::parse_str(
        json_bad_pre["media_id"]
            .as_str()
            .ok_or_else(|| "missing media_id".to_owned())?,
    )?;
    let bad_rec = harness
        .repo
        .get_media_object(bad_id)
        .await?
        .ok_or_else(|| "missing bad record".to_owned())?;
    harness
        .local_fs
        .write_bytes(&bad_rec.object_key, &[0x11_u8; 64])
        .await?;

    // Act
    let (st_mismatch, _) = send_authed(
        &harness.app,
        Method::POST,
        &format!("/api/v1/media/{bad_id}/complete"),
        &jwt,
        None,
    )
    .await?;

    // Assert
    assert_eq!(st_mismatch, StatusCode::BAD_REQUEST);
    assert!(
        harness
            .local_fs
            .head_object(&bad_rec.object_key)
            .await?
            .is_none()
    );
    Ok(())
}

#[tokio::test]
async fn s3_download_url_for_encrypted_media_forces_attachment_encrypted_bin_on_main_and_thumb()
-> TestResult {
    // Arrange
    let (app, jwt, clock, repo) = build_s3_encrypted_harness()?;
    let start = clock.now_utc();
    let (user_id, conv_id, media_id) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    repo.add_member(conv_id, user_id, "MEMBER").await;
    repo.insert_media_object(&NewMediaObject {
        id: media_id,
        usage_scope: MediaUsageScope::Message,
        conversation_id: Some(conv_id),
        uploader_id: user_id,
        storage_backend: StorageBackendKind::S3R2,
        object_key: format!("msg/2026-11-27/{media_id}"),
        thumbnail_object_key: Some(format!("msg/2026-11-27/{media_id}_thumb")),
        file_name: "private.jpg".to_owned(),
        declared_size_bytes: 512,
        sha256_hex: "e".repeat(64),
        thumbnail_sha256_hex: Some("f".repeat(64)),
        media_kind: MediaKindDto::Image,
        width: None,
        height: None,
        expires_at: Some(start + chrono::Duration::days(14)),
        created_at: start,
        idempotency_key: None,
        is_encrypted: true,
    })
    .await?;
    repo.mark_ready(media_id, "application/octet-stream", 512, start)
        .await?;
    let token = issue_token(&jwt, &clock, user_id)?;

    // Act
    let (st, resp) = send_authed(
        &app,
        Method::GET,
        &format!("/api/v1/media/{media_id}/download-url"),
        &token,
        None,
    )
    .await?;
    let main_url = resp["download_url"]
        .as_str()
        .ok_or_else(|| "missing download_url".to_owned())?;
    let thumb_url = resp["thumbnail_download_url"]
        .as_str()
        .ok_or_else(|| "missing thumbnail_download_url".to_owned())?;

    // Assert
    assert_eq!(st, StatusCode::OK);
    assert_eq!(resp["is_encrypted"], true);
    assert_eq!(resp["detected_mime"], "application/octet-stream");
    assert_eq!(resp["file_name"], "encrypted.bin");
    for signed_url in [main_url, thumb_url] {
        assert!(signed_url.contains("application%2Foctet-stream"));
        assert!(signed_url.contains("attachment%3B%20filename%3D%22encrypted.bin%22"));
        assert!(!signed_url.contains("private.jpg"));
    }
    Ok(())
}

#[tokio::test]
async fn encrypted_presign_still_rejects_empty_or_oversized_file_name() -> TestResult {
    let harness = build_local_harness()?;
    let (uploader, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, uploader, "MEMBER").await;
    let jwt = issue_token(&harness.jwt, &harness.clock, uploader)?;
    let sha = "e".repeat(64);

    for bad_name in ["   ".to_owned(), "x".repeat(256)] {
        let (st, body) = send_authed(
            &harness.app,
            Method::POST,
            "/api/v1/media/presign-upload",
            &jwt,
            Some(json!({
                "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": bad_name,
                "declared_size_bytes": 1_024, "media_kind": "IMAGE", "sha256_hex": sha,
                "has_thumbnail": false, "is_encrypted": true
            })),
        )
        .await?;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(body["error_code"], ErrorCode::InvalidInput.as_str());
    }
    Ok(())
}

#[tokio::test]
async fn encrypted_presign_scrubs_filename_and_dimensions_while_keeping_idempotent_retry()
-> TestResult {
    let harness = build_local_harness()?;
    let (uploader, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, uploader, "MEMBER").await;
    let jwt = issue_token(&harness.jwt, &harness.clock, uploader)?;
    let today = harness.clock.now_utc().date_naive();
    let key = "media-idem-sec-w53-l01";
    let payload = json!({
        "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "passport-secret.png",
        "declared_size_bytes": 2_048, "media_kind": "IMAGE", "sha256_hex": "e".repeat(64),
        "width": 1920, "height": 1080, "has_thumbnail": false, "is_encrypted": true
    });

    let (st_1, json_1) = send_authed_with_headers(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &jwt,
        &[("Idempotency-Key", key)],
        Some(payload.clone()),
    )
    .await?;
    let media_id = Uuid::parse_str(
        json_1["media_id"]
            .as_str()
            .ok_or_else(|| "missing media_id".to_owned())?,
    )?;
    let stored = harness
        .repo
        .get_media_object(media_id)
        .await?
        .ok_or_else(|| "missing stored media".to_owned())?;
    let (st_retry, json_retry) = send_authed_with_headers(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &jwt,
        &[("Idempotency-Key", key)],
        Some(payload),
    )
    .await?;

    assert_eq!(st_1, StatusCode::CREATED);
    assert_eq!(stored.file_name, "encrypted.bin");
    assert_eq!(stored.width, None);
    assert_eq!(stored.height, None);
    assert!(stored.is_encrypted);
    assert_eq!(st_retry, StatusCode::OK);
    assert_eq!(json_retry["media_id"], json_1["media_id"]);
    assert_eq!(harness.repo.quota_used(uploader, today).await, 2_048);
    Ok(())
}

type S3HarnessTuple = (
    Router,
    AuthJwtState,
    Arc<FixedClock>,
    Arc<InMemoryMediaRepository>,
);

fn build_s3_encrypted_harness() -> Result<S3HarnessTuple, Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 11, 27, 12, 0, 0)
        .single()
        .ok_or_else(|| "invalid UTC date".to_owned())?;
    let clock = Arc::new(FixedClock::new(start));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [53_u8; 32],
        "chat-server",
        "chat-client",
    ));
    let jwt = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    );
    let s3 = Arc::new(S3PresignedStorage::new(&S3StorageConfig {
        endpoint: "http://127.0.0.1:9000".to_owned(),
        public_endpoint: None,
        region: "us-east-1".to_owned(),
        bucket: "chat-media".to_owned(),
        access_key_id: Redacted::new("minioadmin".to_owned()),
        secret_access_key: Redacted::new("minioadmin".to_owned()),
        path_style: true,
    })?);
    let repo = Arc::new(InMemoryMediaRepository::new());
    let breaker = Arc::new(CircuitBreaker::with_clock(
        CircuitBreakerConfig::default_for(ExternalService::ObjectStorage),
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    )?);
    let media = MediaState {
        repo: Arc::clone(&repo) as Arc<_>,
        storage: s3,
        local_fs: None,
        storage_breaker: breaker,
        config_store: Arc::new(RuntimeConfigStore::new(RuntimeConfig::default())?),
        rate_limiter: Arc::new(RateLimitState::new()),
        disk_probe: Arc::new(NoopDiskUsageProbe),
        clock: Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
        public_base_url: "https://chat.local".to_owned(),
    };
    let app = router().with_state(TestState {
        media,
        jwt: jwt.clone(),
    });
    Ok((app, jwt, clock, repo))
}

fn make_pseudo_ciphertext(len: usize, seed: u8) -> Vec<u8> {
    let mut out = vec![seed; len];
    let header = b"CME1\x00\x01\x00\x00\x11\x22\x33\x44\x55\x66\x77\x88";
    let copy_len = header.len().min(len);
    out[..copy_len].copy_from_slice(&header[..copy_len]);
    out
}

async fn put_stream_part(
    app: &Router,
    jwt: &str,
    uri: &str,
    payload: Vec<u8>,
    sha256: &str,
) -> TestResult {
    let req = Request::builder()
        .method(Method::PUT)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
        .header(header::CONTENT_LENGTH, payload.len().to_string())
        .header("x-amz-content-sha256", sha256)
        .body(Body::from(payload))?;
    assert_eq!(app.clone().oneshot(req).await?.status(), StatusCode::OK);
    Ok(())
}

async fn assert_encrypted_stream_headers(app: &Router, jwt: &str, uri: &str) -> TestResult {
    let req = Request::builder()
        .method(Method::GET)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
        .header(header::RANGE, "bytes=0-15")
        .body(Body::empty())?;
    let resp = app.clone().oneshot(req).await?;
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        resp.headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/octet-stream")
    );
    assert_eq!(
        resp.headers()
            .get(header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok()),
        Some("attachment; filename=\"encrypted.bin\"")
    );
    assert_eq!(
        resp.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    Ok(())
}
