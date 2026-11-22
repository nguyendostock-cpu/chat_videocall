use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{TimeZone, Utc};
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::error::ErrorCode;
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
use chat_common::storage::{
    LocalFsStorage, ObjectStorage as _, S3PresignedStorage, S3StorageConfig,
};
use chat_sync_engine::ttl_gc::NoopDiskUsageProbe;

use crate::circuit_breaker::{CircuitBreaker, CircuitBreakerConfig, ExternalService};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::session::MokaSessionRevocationCache;

use super::{
    InMemoryMediaRepository, MediaKindDto, MediaRepository as _, MediaState, MediaUsageScope,
    NewMediaObject, build_media_object_keys, router,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Minimal valid 1x1 PNG header bytes recognized by `infer` as `image/png`.
const VALID_PNG_BYTES: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89,
];
/// Minimal valid JPEG SOI + APP0 JFIF header recognized by `infer` as `image/jpeg`.
const VALID_JPEG_BYTES: &[u8] = &[
    0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01,
    0x00, 0x01, 0x00, 0x00, 0xFF, 0xD9,
];

#[derive(Clone)]
struct TestState {
    media: MediaState,
    jwt: AuthJwtState,
}

impl FromRef<TestState> for MediaState {
    fn from_ref(input: &TestState) -> Self {
        input.media.clone()
    }
}

impl FromRef<TestState> for AuthJwtState {
    fn from_ref(input: &TestState) -> Self {
        input.jwt.clone()
    }
}

struct LocalHarness {
    _dir: tempfile::TempDir,
    app: Router,
    jwt: AuthJwtState,
    clock: Arc<FixedClock>,
    repo: Arc<InMemoryMediaRepository>,
    local_fs: Arc<LocalFsStorage>,
}

fn build_local_harness() -> Result<LocalHarness, Box<dyn std::error::Error>> {
    let dir = tempdir()?;
    let start = Utc
        .with_ymd_and_hms(2026, 11, 22, 12, 0, 0)
        .single()
        .ok_or_else(|| "invalid UTC date".to_owned())?;
    let clock = Arc::new(FixedClock::new(start));
    let codec = Arc::new(Ed25519JwtCodec::from_seed(
        [51_u8; 32],
        "chat-server",
        "chat-client",
    ));
    let jwt = AuthJwtState::new(
        codec,
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    );
    let repo = Arc::new(InMemoryMediaRepository::new());
    let local_fs = Arc::new(LocalFsStorage::new(dir.path(), "https://chat.local"));
    let breaker = Arc::new(CircuitBreaker::with_clock(
        CircuitBreakerConfig::default_for(ExternalService::ObjectStorage),
        Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>,
    )?);
    let media = MediaState {
        repo: Arc::clone(&repo) as Arc<_>,
        storage: Arc::clone(&local_fs) as Arc<_>,
        local_fs: Some(Arc::clone(&local_fs)),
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
    Ok(LocalHarness {
        _dir: dir,
        app,
        jwt,
        clock,
        repo,
        local_fs,
    })
}

fn issue_token(jwt: &AuthJwtState, clock: &FixedClock, user_id: Uuid) -> Result<String, String> {
    jwt.jwt_codec
        .issue_access_token(
            user_id,
            Uuid::now_v7(),
            1,
            clock.now_unix_secs(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .map(|tok| tok.expose().clone())
        .map_err(|err| format!("issue token failed: {err}"))
}

async fn read_json(
    resp: axum::response::Response,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 128 * 1024).await?;
    let val = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)?
    };
    Ok((status, val))
}

async fn send_authed(
    app: &Router,
    method: Method,
    uri: &str,
    jwt: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {jwt}"));
    let payload = match body {
        Some(v) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    read_json(app.clone().oneshot(builder.body(payload)?).await?).await
}

async fn presign_image_with_thumb(
    app: &Router,
    jwt: &str,
    conv_id: Uuid,
    main_len: u64,
    thumb_len: u64,
) -> Result<Uuid, Box<dyn std::error::Error>> {
    let (st, json) = send_authed(
        app,
        Method::POST,
        "/api/v1/media/presign-upload",
        jwt,
        Some(json!({
            "usage_scope": "MESSAGE",
            "conversation_id": conv_id,
            "file_name": "valid.png",
            "declared_size_bytes": main_len,
            "media_kind": "IMAGE",
            "sha256_hex": "d".repeat(64),
            "width": 1,
            "height": 1,
            "has_thumbnail": true,
            "thumbnail_size_bytes": thumb_len
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let id_str = json["media_id"]
        .as_str()
        .ok_or_else(|| "missing media_id".to_owned())?;
    Ok(Uuid::parse_str(id_str)?)
}

#[test]
fn media_object_key_prefixes_separate_ttl_messages_from_persistent_avatars() -> TestResult {
    // Arrange
    let (owner, media) = (Uuid::now_v7(), Uuid::now_v7());
    let date =
        chrono::NaiveDate::from_ymd_opt(2026, 11, 22).ok_or_else(|| "invalid date".to_owned())?;

    // Act
    let (msg_key, msg_thumb) =
        build_media_object_keys(MediaUsageScope::Message, owner, media, date, true);
    let (av_key, av_thumb) =
        build_media_object_keys(MediaUsageScope::Avatar, owner, media, date, false);

    // Assert
    assert_eq!(msg_key, format!("msg/2026-11-22/{media}"));
    assert_eq!(msg_thumb, Some(format!("msg/2026-11-22/{media}_thumb")));
    assert_eq!(av_key, format!("avatar/{owner}/{media}"));
    assert!(av_thumb.is_none());
    Ok(())
}

#[tokio::test]
async fn atomic_quota_reservation_handles_50_concurrent_presign_requests_without_exceeding_100_mib()
-> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let payload = json!({
        "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "photo.png",
        "declared_size_bytes": 5_u64 * 1024 * 1024, "media_kind": "IMAGE",
        "sha256_hex": "a".repeat(64), "width": 1024, "height": 768, "has_thumbnail": false
    })
    .to_string();

    // Act: spawn 50 concurrent presign requests
    let mut handles = Vec::with_capacity(50);
    for _ in 0..50 {
        let (app, tok, body) = (harness.app.clone(), token.clone(), payload.clone());
        handles.push(tokio::spawn(async move {
            let req = Request::builder()
                .method(Method::POST)
                .uri("/api/v1/media/presign-upload")
                .header(header::AUTHORIZATION, format!("Bearer {tok}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body));
            match req {
                Ok(r) => app.oneshot(r).await.map(|resp| resp.status()).ok(),
                Err(_) => None,
            }
        }));
    }

    let (mut created_count, mut quota_exceeded_count) = (0_usize, 0_usize);
    for h in handles {
        if let Ok(Some(st)) = h.await {
            if st == StatusCode::CREATED {
                created_count += 1;
            } else if st == StatusCode::TOO_MANY_REQUESTS {
                quota_exceeded_count += 1;
            }
        }
    }
    let total_used = harness
        .repo
        .quota_used(user_id, harness.clock.now_utc().date_naive())
        .await;

    // Assert
    assert_eq!(created_count, 20);
    assert_eq!(quota_exceeded_count, 30);
    assert_eq!(total_used, 104_857_600);
    Ok(())
}

#[tokio::test]
async fn spoofed_main_or_thumbnail_deletes_both_objects_and_keeps_quota_while_5xx_refunds_quota()
-> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let today = harness.clock.now_utc().date_naive();
    let bad_thumb = b"<!DOCTYPE html><script>alert(1)</script>";
    let (main_len, thumb_len) = (
        u64::try_from(VALID_PNG_BYTES.len())?,
        u64::try_from(bad_thumb.len())?,
    );
    let media_id =
        presign_image_with_thumb(&harness.app, &token, conv_id, main_len, thumb_len).await?;
    let rec = harness
        .repo
        .get_media_object(media_id)
        .await?
        .ok_or("missing media")?;
    let thumb_key = rec
        .thumbnail_object_key
        .clone()
        .ok_or("missing thumb key")?;
    harness
        .local_fs
        .write_bytes(&rec.object_key, VALID_PNG_BYTES)
        .await?;
    harness.local_fs.write_bytes(&thumb_key, bad_thumb).await?;

    // Act 1: POST /complete -> 400 INVALID_INPUT, BOTH deleted, quota KEPT reserved
    let complete_uri = format!("/api/v1/media/{media_id}/complete");
    let (comp_st, comp_json) =
        send_authed(&harness.app, Method::POST, &complete_uri, &token, None).await?;
    let quota_after_spoof = harness.repo.quota_used(user_id, today).await;

    // Act 2: Inject DB 5xx on next presign -> quota MUST be refunded
    harness.repo.fail_next_insert().await;
    let retry_body = json!({
        "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "retry.png",
        "declared_size_bytes": 1_000_000, "media_kind": "IMAGE",
        "sha256_hex": "c".repeat(64), "has_thumbnail": false
    });
    let (st_5xx, _) = send_authed(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        Some(retry_body),
    )
    .await?;
    let quota_after_5xx = harness.repo.quota_used(user_id, today).await;

    // Assert
    assert_eq!(comp_st, StatusCode::BAD_REQUEST);
    assert_eq!(comp_json["error_code"], ErrorCode::InvalidInput.as_str());
    assert!(
        harness
            .local_fs
            .head_object(&rec.object_key)
            .await?
            .is_none()
    );
    assert!(harness.local_fs.head_object(&thumb_key).await?.is_none());
    assert_eq!(quota_after_spoof, main_len + thumb_len);
    assert_eq!(st_5xx, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(quota_after_5xx, main_len + thumb_len);
    Ok(())
}

#[tokio::test]
async fn spoofed_svg_main_image_deletes_both_main_and_valid_thumbnail() -> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let svg_payload = b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"></svg>";
    let (main_len, thumb_len) = (
        u64::try_from(svg_payload.len())?,
        u64::try_from(VALID_JPEG_BYTES.len())?,
    );
    let media_id =
        presign_image_with_thumb(&harness.app, &token, conv_id, main_len, thumb_len).await?;
    let rec = harness
        .repo
        .get_media_object(media_id)
        .await?
        .ok_or_else(|| "missing record".to_owned())?;
    let thumb_key = rec
        .thumbnail_object_key
        .clone()
        .ok_or_else(|| "missing thumb key".to_owned())?;
    harness
        .local_fs
        .write_bytes(&rec.object_key, svg_payload)
        .await?;
    harness
        .local_fs
        .write_bytes(&thumb_key, VALID_JPEG_BYTES)
        .await?;

    // Act
    let (st, body) = send_authed(
        &harness.app,
        Method::POST,
        &format!("/api/v1/media/{media_id}/complete"),
        &token,
        None,
    )
    .await?;

    // Assert
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(body["error_code"], ErrorCode::InvalidInput.as_str());
    assert!(
        harness
            .local_fs
            .head_object(&rec.object_key)
            .await?
            .is_none()
    );
    assert!(harness.local_fs.head_object(&thumb_key).await?.is_none());
    assert_eq!(
        harness
            .repo
            .quota_used(user_id, harness.clock.now_utc().date_naive())
            .await,
        main_len + thumb_len
    );
    Ok(())
}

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
        region: "us-east-1".to_owned(),
        bucket: "chat-media".to_owned(),
        access_key_id: chat_common::security::Redacted::new("minioadmin".to_owned()),
        secret_access_key: chat_common::security::Redacted::new("minioadmin".to_owned()),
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
        storage_backend: chat_common::storage::StorageBackendKind::S3R2,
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
