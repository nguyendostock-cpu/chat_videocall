//! Unit tests for `LocalFsStorage` upload/stream range downloads, SHA-256 integrity, 410 expiration, and S3 `SigV4` signing.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{TimeZone, Utc};
use serde_json::json;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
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
    InMemoryMediaRepository, MediaKindDto, MediaRepository as _, MediaState, MediaUsageScope,
    NewMediaObject, router,
};
use super::fixtures::{
    TestResult, TestState, VALID_JPEG_BYTES, VALID_PNG_BYTES, build_local_harness,
    count_part_files, issue_token, presign_image_with_thumb_hashes, send_authed, sha256_hex,
};

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn full_local_stream_upload_idempotent_complete_range_download_and_410_media_expired()
-> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (uploader, peer, outsider, conv_id) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    harness.repo.add_member(conv_id, uploader, "OWNER").await;
    harness.repo.add_member(conv_id, peer, "MEMBER").await;
    let uploader_jwt = issue_token(&harness.jwt, &harness.clock, uploader)?;
    let peer_jwt = issue_token(&harness.jwt, &harness.clock, peer)?;
    let outsider_jwt = issue_token(&harness.jwt, &harness.clock, outsider)?;
    let (main_len, thumb_len) = (
        u64::try_from(VALID_PNG_BYTES.len())?,
        u64::try_from(VALID_JPEG_BYTES.len())?,
    );
    let main_sha = sha256_hex(VALID_PNG_BYTES);
    let thumb_sha = sha256_hex(VALID_JPEG_BYTES);
    let media_id = presign_image_with_thumb_hashes(
        &harness.app,
        &uploader_jwt,
        conv_id,
        main_len,
        &main_sha,
        thumb_len,
        Some(&thumb_sha),
    )
    .await?;

    // Act 1: PUT upload-stream for main and thumbnail with matching x-amz-content-sha256
    for (uri, len, payload, digest) in [
        (
            format!("/api/v1/media/{media_id}/upload-stream"),
            main_len,
            VALID_PNG_BYTES,
            main_sha.as_str(),
        ),
        (
            format!("/api/v1/media/{media_id}/upload-stream?part=thumbnail"),
            thumb_len,
            VALID_JPEG_BYTES,
            thumb_sha.as_str(),
        ),
    ] {
        let req = Request::builder()
            .method(Method::PUT)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {uploader_jwt}"))
            .header(header::CONTENT_LENGTH, len.to_string())
            .header("x-amz-content-sha256", digest)
            .body(Body::from(payload))?;
        assert_eq!(
            harness.app.clone().oneshot(req).await?.status(),
            StatusCode::OK
        );
    }

    // Act 2: Complete twice (idempotent 200 OK)
    let (comp_st_1, comp_json_1) = send_authed(
        &harness.app,
        Method::POST,
        &format!("/api/v1/media/{media_id}/complete"),
        &uploader_jwt,
        None,
    )
    .await?;
    let (comp_st_2, _) = send_authed(
        &harness.app,
        Method::POST,
        &format!("/api/v1/media/{media_id}/complete"),
        &uploader_jwt,
        None,
    )
    .await?;

    // Act 3: Peer download-url returns sha256_hex & thumbnail_sha256_hex; Outsider denied 403
    let (dl_st, dl_json) = send_authed(
        &harness.app,
        Method::GET,
        &format!("/api/v1/media/{media_id}/download-url"),
        &peer_jwt,
        None,
    )
    .await?;
    let (idor_st, _) = send_authed(
        &harness.app,
        Method::GET,
        &format!("/api/v1/media/{media_id}/download-url"),
        &outsider_jwt,
        None,
    )
    .await?;
    let range_req = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/v1/media/{media_id}/stream"))
        .header(header::AUTHORIZATION, format!("Bearer {peer_jwt}"))
        .header(header::RANGE, "bytes=0-7")
        .body(Body::empty())?;
    let range_resp = harness.app.clone().oneshot(range_req).await?;
    let range_st = range_resp.status();
    let nosniff = range_resp
        .headers()
        .get("x-content-type-options")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let range_bytes = axum::body::to_bytes(range_resp.into_body(), 1024).await?;

    // Act 4: Mark EXPIRED -> download-url returns 410 GONE (`MEDIA_EXPIRED`)
    harness.repo.set_status(media_id, "EXPIRED").await;
    let (exp_st, exp_json) = send_authed(
        &harness.app,
        Method::GET,
        &format!("/api/v1/media/{media_id}/download-url"),
        &peer_jwt,
        None,
    )
    .await?;

    // Assert
    assert_eq!(comp_st_1, StatusCode::OK);
    assert_eq!(comp_st_2, StatusCode::OK);
    assert_eq!(comp_json_1["detected_mime"], "image/png");
    assert_eq!(dl_st, StatusCode::OK);
    assert_eq!(dl_json["sha256_hex"], main_sha);
    assert_eq!(dl_json["thumbnail_sha256_hex"], thumb_sha);
    assert_eq!(dl_json["is_encrypted"], false);
    assert_eq!(idor_st, StatusCode::FORBIDDEN);
    assert_eq!(range_st, StatusCode::PARTIAL_CONTENT);
    assert_eq!(nosniff.as_deref(), Some("nosniff"));
    assert_eq!(
        range_bytes.as_ref(),
        VALID_PNG_BYTES.get(0..8).unwrap_or(&[])
    );
    assert_eq!(exp_st, StatusCode::GONE);
    assert_eq!(exp_json["error_code"], ErrorCode::MediaExpired.as_str());
    assert_eq!(count_part_files(harness.dir.path())?, 0);
    Ok(())
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn local_upload_stream_enforces_sha256_on_main_thumbnail_header_and_multi_chunk_and_cleans_tmp()
-> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (uploader, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, uploader, "MEMBER").await;
    let jwt = issue_token(&harness.jwt, &harness.clock, uploader)?;

    let mut multi_chunk = Vec::with_capacity(150 * 1024);
    multi_chunk.extend_from_slice(VALID_PNG_BYTES);
    multi_chunk.resize(150 * 1024, 0x5A);
    let main_sha = sha256_hex(&multi_chunk);
    let thumb_sha = sha256_hex(VALID_JPEG_BYTES);
    let media_id = presign_image_with_thumb_hashes(
        &harness.app,
        &jwt,
        conv_id,
        u64::try_from(multi_chunk.len())?,
        &main_sha,
        u64::try_from(VALID_JPEG_BYTES.len())?,
        Some(&thumb_sha),
    )
    .await?;
    let rec = harness
        .repo
        .get_media_object(media_id)
        .await?
        .ok_or_else(|| "missing record".to_owned())?;
    let thumb_key = rec
        .thumbnail_object_key
        .clone()
        .ok_or_else(|| "missing thumb key".to_owned())?;

    // Act 1: Corrupted 1-byte main payload rejected with 400 + no final file + no .part.*
    let mut bad_main = multi_chunk.clone();
    if let Some(last) = bad_main.last_mut() {
        *last ^= 0x01;
    }
    let bad_main_resp = harness
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/v1/media/{media_id}/upload-stream"))
                .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
                .header(header::CONTENT_LENGTH, bad_main.len().to_string())
                .body(Body::from(bad_main))?,
        )
        .await?;
    assert_eq!(bad_main_resp.status(), StatusCode::BAD_REQUEST);
    assert!(
        harness
            .local_fs
            .head_object(&rec.object_key)
            .await?
            .is_none()
    );
    assert_eq!(count_part_files(harness.dir.path())?, 0);

    // Act 2: Corrupted thumbnail payload rejected with 400 + no final thumb + no .part.*
    let mut bad_thumb = VALID_JPEG_BYTES.to_vec();
    if let Some(last) = bad_thumb.last_mut() {
        *last ^= 0xFF;
    }
    let bad_thumb_resp = harness
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!(
                    "/api/v1/media/{media_id}/upload-stream?part=thumbnail"
                ))
                .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
                .header(header::CONTENT_LENGTH, bad_thumb.len().to_string())
                .body(Body::from(bad_thumb))?,
        )
        .await?;
    assert_eq!(bad_thumb_resp.status(), StatusCode::BAD_REQUEST);
    assert!(harness.local_fs.head_object(&thumb_key).await?.is_none());
    assert_eq!(count_part_files(harness.dir.path())?, 0);

    // Act 3: Valid main body with mismatched x-amz-content-sha256 header rejected with 400
    let bad_hdr_resp = harness
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/v1/media/{media_id}/upload-stream"))
                .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
                .header(header::CONTENT_LENGTH, multi_chunk.len().to_string())
                .header("x-amz-content-sha256", "f".repeat(64))
                .body(Body::from(multi_chunk.clone()))?,
        )
        .await?;
    assert_eq!(bad_hdr_resp.status(), StatusCode::BAD_REQUEST);
    assert!(
        harness
            .local_fs
            .head_object(&rec.object_key)
            .await?
            .is_none()
    );
    assert_eq!(count_part_files(harness.dir.path())?, 0);

    // Act 4: Valid multi-chunk main body with UNSIGNED-PAYLOAD header succeeds (verified vs record)
    let ok_main_resp = harness
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/v1/media/{media_id}/upload-stream"))
                .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
                .header(header::CONTENT_LENGTH, multi_chunk.len().to_string())
                .header("x-amz-content-sha256", "UNSIGNED-PAYLOAD")
                .body(Body::from(multi_chunk.clone()))?,
        )
        .await?;
    assert_eq!(ok_main_resp.status(), StatusCode::OK);
    assert_eq!(
        harness
            .local_fs
            .head_object(&rec.object_key)
            .await?
            .map(|h| h.content_length),
        Some(u64::try_from(multi_chunk.len())?)
    );
    assert_eq!(count_part_files(harness.dir.path())?, 0);
    Ok(())
}

#[tokio::test]
async fn s3_download_url_signs_only_sigv4_disposition_and_content_type_without_nosniff()
-> TestResult {
    // Arrange
    let s3 = build_s3_harness()?;
    let start = s3.clock.now_utc();
    let (user_id, conv_id, media_id) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    s3.repo.add_member(conv_id, user_id, "MEMBER").await;
    s3.repo
        .insert_media_object(&NewMediaObject {
            id: media_id,
            usage_scope: MediaUsageScope::Message,
            conversation_id: Some(conv_id),
            uploader_id: user_id,
            storage_backend: StorageBackendKind::S3R2,
            object_key: format!("msg/2026-11-22/{media_id}"),
            thumbnail_object_key: None,
            file_name: "report.pdf".to_owned(),
            declared_size_bytes: 128,
            sha256_hex: "e".repeat(64),
            thumbnail_sha256_hex: None,
            media_kind: MediaKindDto::File,
            width: None,
            height: None,
            expires_at: Some(start + chrono::Duration::days(14)),
            created_at: start,
            idempotency_key: None,
            is_encrypted: false,
        })
        .await?;
    s3.repo
        .mark_ready(media_id, "application/pdf", 128, start)
        .await?;
    let token = issue_token(&s3.jwt, &s3.clock, user_id)?;

    // Act
    let (st, json) = send_authed(
        &s3.app,
        Method::GET,
        &format!("/api/v1/media/{media_id}/download-url"),
        &token,
        None,
    )
    .await?;
    let url = json["download_url"]
        .as_str()
        .ok_or_else(|| "missing download_url".to_owned())?;

    // Assert
    assert_eq!(st, StatusCode::OK);
    assert_eq!(json["sha256_hex"], "e".repeat(64));
    assert!(json["thumbnail_sha256_hex"].is_null());
    assert_eq!(json["is_encrypted"], false);
    assert!(url.contains("response-content-disposition="));
    assert!(url.contains("response-content-type="));
    assert!(url.contains("X-Amz-Signature="));
    assert!(!url.to_ascii_lowercase().contains("x-content-type-options"));
    Ok(())
}

#[tokio::test]
async fn s3_presign_upload_signs_real_sha256_for_main_and_thumbnail_with_unsigned_fallback()
-> TestResult {
    // Arrange
    let s3 = build_s3_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    s3.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&s3.jwt, &s3.clock, user_id)?;
    let main_sha = sha256_hex(VALID_PNG_BYTES);
    let thumb_sha_upper = sha256_hex(VALID_JPEG_BYTES).to_ascii_uppercase();
    let thumb_sha_lower = thumb_sha_upper.to_ascii_lowercase();

    // Act 1: With thumbnail_sha256_hex -> both headers carry 64-lowercase-hex
    let (st_with_thumb_sha, with_thumb_sha) = send_authed(
        &s3.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        Some(json!({
            "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "photo.png",
            "declared_size_bytes": VALID_PNG_BYTES.len(), "media_kind": "IMAGE",
            "sha256_hex": main_sha, "has_thumbnail": true,
            "thumbnail_size_bytes": VALID_JPEG_BYTES.len(),
            "thumbnail_sha256_hex": thumb_sha_upper
        })),
    )
    .await?;

    // Act 2: Without thumbnail_sha256_hex -> main carries hex, thumbnail falls back to UNSIGNED-PAYLOAD
    let (st_no_thumb_sha, no_thumb_sha) = send_authed(
        &s3.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        Some(json!({
            "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "photo2.png",
            "declared_size_bytes": VALID_PNG_BYTES.len(), "media_kind": "IMAGE",
            "sha256_hex": main_sha, "has_thumbnail": true,
            "thumbnail_size_bytes": VALID_JPEG_BYTES.len()
        })),
    )
    .await?;

    // Assert
    assert_eq!(st_with_thumb_sha, StatusCode::CREATED);
    assert_eq!(
        with_thumb_sha["required_headers"]["x-amz-content-sha256"],
        main_sha
    );
    assert_eq!(
        with_thumb_sha["thumbnail_required_headers"]["x-amz-content-sha256"],
        thumb_sha_lower
    );
    assert_eq!(st_no_thumb_sha, StatusCode::CREATED);
    assert_eq!(
        no_thumb_sha["required_headers"]["x-amz-content-sha256"],
        main_sha
    );
    assert_eq!(
        no_thumb_sha["thumbnail_required_headers"]["x-amz-content-sha256"],
        "UNSIGNED-PAYLOAD"
    );
    Ok(())
}

struct S3Harness {
    app: Router,
    jwt: AuthJwtState,
    clock: Arc<FixedClock>,
    repo: Arc<InMemoryMediaRepository>,
}

fn build_s3_harness() -> Result<S3Harness, Box<dyn std::error::Error>> {
    let start = Utc
        .with_ymd_and_hms(2026, 11, 22, 12, 0, 0)
        .single()
        .ok_or_else(|| "invalid UTC date".to_owned())?;
    let clock = Arc::new(FixedClock::new(start));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [52_u8; 32],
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
    Ok(S3Harness {
        app,
        jwt,
        clock,
        repo,
    })
}
