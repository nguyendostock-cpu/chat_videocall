//! Unit tests for `LocalFsStorage` upload/stream range downloads, 410 expiration, and S3 `SigV4` signing.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{TimeZone, Utc};
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::error::ErrorCode;
use chat_common::security::{Ed25519JwtCodec, Redacted};
use chat_common::storage::{S3PresignedStorage, S3StorageConfig, StorageBackendKind};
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
    TestResult, TestState, VALID_JPEG_BYTES, VALID_PNG_BYTES, build_local_harness, issue_token,
    presign_image_with_thumb, send_authed,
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
    let media_id =
        presign_image_with_thumb(&harness.app, &uploader_jwt, conv_id, main_len, thumb_len).await?;

    // Act 1: PUT upload-stream for main and thumbnail
    for (uri, len, payload) in [
        (
            format!("/api/v1/media/{media_id}/upload-stream"),
            main_len,
            VALID_PNG_BYTES,
        ),
        (
            format!("/api/v1/media/{media_id}/upload-stream?part=thumbnail"),
            thumb_len,
            VALID_JPEG_BYTES,
        ),
    ] {
        let req = Request::builder()
            .method(Method::PUT)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {uploader_jwt}"))
            .header(header::CONTENT_LENGTH, len.to_string())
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

    // Act 3: Outsider denied 403; Peer downloads Range bytes=0-7 with nosniff header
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
    assert_eq!(idor_st, StatusCode::FORBIDDEN);
    assert_eq!(range_st, StatusCode::PARTIAL_CONTENT);
    assert_eq!(nosniff.as_deref(), Some("nosniff"));
    assert_eq!(
        range_bytes.as_ref(),
        VALID_PNG_BYTES.get(0..8).unwrap_or(&[])
    );
    assert_eq!(exp_st, StatusCode::GONE);
    assert_eq!(exp_json["error_code"], ErrorCode::MediaExpired.as_str());
    Ok(())
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn s3_download_url_signs_only_sigv4_disposition_and_content_type_without_nosniff()
-> TestResult {
    // Arrange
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
    let (user_id, conv_id, media_id) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    repo.add_member(conv_id, user_id, "MEMBER").await;
    repo.insert_media_object(&NewMediaObject {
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
        media_kind: MediaKindDto::File,
        width: None,
        height: None,
        expires_at: Some(start + chrono::Duration::days(14)),
        created_at: start,
    })
    .await?;
    repo.mark_ready(media_id, "application/pdf", 128, start)
        .await?;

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
    let token = issue_token(&jwt, &clock, user_id)?;

    // Act
    let (st, json) = send_authed(
        &app,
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
    assert!(url.contains("response-content-disposition="));
    assert!(url.contains("response-content-type="));
    assert!(url.contains("X-Amz-Signature="));
    assert!(!url.to_ascii_lowercase().contains("x-content-type-options"));
    Ok(())
}
