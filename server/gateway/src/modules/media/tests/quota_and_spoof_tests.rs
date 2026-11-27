//! Unit tests for media object key prefixes, atomic 100 MiB quota reservation, and magic-byte spoof guards.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use serde_json::json;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::Clock as _;
use chat_common::error::ErrorCode;
use chat_common::storage::ObjectStorage as _;

use super::super::{MediaRepository as _, MediaUsageScope, build_media_object_keys};
use super::fixtures::{
    TestResult, VALID_JPEG_BYTES, VALID_PNG_BYTES, build_local_harness, issue_token,
    presign_image_with_thumb, send_authed, send_authed_with_headers,
};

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
async fn presign_rejects_invalid_thumbnail_sha256_inputs() -> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&harness.jwt, &harness.clock, user_id)?;

    // Act 1: Reject thumbnail_sha256_hex when has_thumbnail == false
    let (st_no_thumb, body_no_thumb) = send_authed(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        Some(json!({
            "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "photo.png",
            "declared_size_bytes": 128, "media_kind": "IMAGE", "sha256_hex": "a".repeat(64),
            "has_thumbnail": false, "thumbnail_sha256_hex": "b".repeat(64)
        })),
    )
    .await?;

    // Act 2: Reject invalid thumbnail_sha256_hex when has_thumbnail == true
    let (st_bad_hex, body_bad_hex) = send_authed(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        Some(json!({
            "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "photo.png",
            "declared_size_bytes": 128, "media_kind": "IMAGE", "sha256_hex": "a".repeat(64),
            "has_thumbnail": true, "thumbnail_size_bytes": 64, "thumbnail_sha256_hex": "not-64-hex"
        })),
    )
    .await?;

    // Assert
    assert_eq!(st_no_thumb, StatusCode::BAD_REQUEST);
    assert_eq!(
        body_no_thumb["error_code"],
        ErrorCode::InvalidInput.as_str()
    );
    assert_eq!(st_bad_hex, StatusCode::BAD_REQUEST);
    assert_eq!(body_bad_hex["error_code"], ErrorCode::InvalidInput.as_str());
    Ok(())
}

#[tokio::test]
async fn presign_persists_normalized_thumbnail_sha256_hex() -> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let upper_thumb_sha = "AbCd".repeat(16);

    // Act
    let (st_ok, body_ok) = send_authed(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        Some(json!({
            "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "photo.png",
            "declared_size_bytes": 128, "media_kind": "IMAGE", "sha256_hex": "A".repeat(64),
            "has_thumbnail": true, "thumbnail_size_bytes": 64,
            "thumbnail_sha256_hex": upper_thumb_sha
        })),
    )
    .await?;
    let media_id = Uuid::parse_str(
        body_ok["media_id"]
            .as_str()
            .ok_or_else(|| "missing media_id".to_owned())?,
    )?;
    let stored = harness
        .repo
        .get_media_object(media_id)
        .await?
        .ok_or_else(|| "missing stored media".to_owned())?;

    // Assert
    assert_eq!(st_ok, StatusCode::CREATED);
    assert_eq!(stored.sha256_hex.as_deref(), Some("a".repeat(64).as_str()));
    assert_eq!(
        stored.thumbnail_sha256_hex.as_deref(),
        Some(upper_thumb_sha.to_ascii_lowercase().as_str())
    );
    Ok(())
}

#[tokio::test]
async fn presign_idempotency_key_repeats_5_times_same_media_id_and_single_quota_deduction()
-> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let today = harness.clock.now_utc().date_naive();
    let key = "media-upload-idem-key-001";
    let (main_len, thumb_len) = (2_048_u64, 256_u64);
    let body = json!({
        "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "photo.png",
        "declared_size_bytes": main_len, "media_kind": "IMAGE", "sha256_hex": "a".repeat(64),
        "width": 640, "height": 480, "has_thumbnail": true,
        "thumbnail_size_bytes": thumb_len, "thumbnail_sha256_hex": "b".repeat(64)
    });

    // Act: repeat 5 times with same Idempotency-Key
    let mut first_media_id = String::new();
    for attempt in 0..5_usize {
        let (st, resp) = send_authed_with_headers(
            &harness.app,
            Method::POST,
            "/api/v1/media/presign-upload",
            &token,
            &[("Idempotency-Key", key)],
            Some(body.clone()),
        )
        .await?;
        let media_id = resp["media_id"]
            .as_str()
            .ok_or_else(|| "missing media_id".to_owned())?
            .to_owned();
        if attempt == 0 {
            assert_eq!(st, StatusCode::CREATED);
            first_media_id = media_id;
        } else {
            assert_eq!(st, StatusCode::OK);
            assert_eq!(media_id, first_media_id);
        }
        assert!(resp["upload_url"].as_str().is_some());
        assert!(resp["thumbnail_upload_url"].as_str().is_some());
    }

    // Assert: quota deducted strictly 1x
    assert_eq!(
        harness.repo.quota_used(user_id, today).await,
        main_len + thumb_len
    );
    Ok(())
}

#[tokio::test]
async fn presign_idempotency_key_handles_concurrent_race_with_single_quota_deduction() -> TestResult
{
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let today = harness.clock.now_utc().date_naive();
    let body = json!({
        "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "race.png",
        "declared_size_bytes": 4_096, "media_kind": "IMAGE", "sha256_hex": "a".repeat(64),
        "has_thumbnail": false
    });

    // Act: 8 parallel requests with identical Idempotency-Key
    let mut handles = Vec::with_capacity(8);
    for _ in 0..8 {
        let (app, tok, payload) = (harness.app.clone(), token.clone(), body.clone());
        handles.push(tokio::spawn(async move {
            send_authed_with_headers(
                &app,
                Method::POST,
                "/api/v1/media/presign-upload",
                &tok,
                &[("Idempotency-Key", "media-upload-race-key-002")],
                Some(payload),
            )
            .await
            .ok()
            .map(|(st, json)| (st, json["media_id"].as_str().map(str::to_owned)))
        }));
    }

    // Assert: 1x CREATED + 7x OK, identical media_id, strictly 1x quota
    let (mut created, mut ok) = (0_usize, 0_usize);
    let mut expected_id: Option<String> = None;
    for handle in handles {
        let (st, media_id) = handle
            .await?
            .ok_or_else(|| "concurrent presign failed".to_owned())?;
        let media_id = media_id.ok_or_else(|| "missing media_id".to_owned())?;
        created += usize::from(st == StatusCode::CREATED);
        ok += usize::from(st == StatusCode::OK);
        if let Some(ref first) = expected_id {
            assert_eq!(&media_id, first);
        } else {
            expected_id = Some(media_id);
        }
    }
    assert_eq!((created, ok), (1, 7));
    assert_eq!(harness.repo.quota_used(user_id, today).await, 4_096);
    Ok(())
}

#[tokio::test]
async fn presign_idempotency_key_mismatch_returns_409_without_extra_quota() -> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let today = harness.clock.now_utc().date_naive();
    let key = "media-idem-conflict-001";
    let base_body = json!({
        "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "doc.png",
        "declared_size_bytes": 1_024, "media_kind": "IMAGE", "sha256_hex": "a".repeat(64),
        "has_thumbnail": false
    });
    let (st_first, _) = send_authed_with_headers(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        &[("Idempotency-Key", key)],
        Some(base_body.clone()),
    )
    .await?;
    assert_eq!(st_first, StatusCode::CREATED);

    // Act: mutate sha256_hex and declared_size_bytes under same Idempotency-Key
    let mut diff_hash = base_body.clone();
    diff_hash["sha256_hex"] = json!("f".repeat(64));
    let (st_hash, json_hash) = send_authed_with_headers(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        &[("Idempotency-Key", key)],
        Some(diff_hash),
    )
    .await?;
    let mut diff_size = base_body;
    diff_size["declared_size_bytes"] = json!(2_048);
    let (st_size, json_size) = send_authed_with_headers(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        &[("Idempotency-Key", key)],
        Some(diff_size),
    )
    .await?;

    // Assert
    assert_eq!(st_hash, StatusCode::CONFLICT);
    assert_eq!(json_hash["error_code"], ErrorCode::Conflict.as_str());
    assert_eq!(st_size, StatusCode::CONFLICT);
    assert_eq!(json_size["error_code"], ErrorCode::Conflict.as_str());
    assert_eq!(harness.repo.quota_used(user_id, today).await, 1_024);
    Ok(())
}

async fn presign_with_key(
    app: &axum::Router,
    token: &str,
    key: &str,
    body: serde_json::Value,
) -> Result<(StatusCode, serde_json::Value), Box<dyn std::error::Error>> {
    send_authed_with_headers(
        app,
        Method::POST,
        "/api/v1/media/presign-upload",
        token,
        &[("Idempotency-Key", key)],
        Some(body),
    )
    .await
}

#[tokio::test]
async fn presign_idempotency_key_replays_ready_and_returns_410_on_revoked_or_expired() -> TestResult
{
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let key = "media-idem-lifecycle-001";
    let body = json!({
        "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "doc.png",
        "declared_size_bytes": 1_024, "media_kind": "IMAGE", "sha256_hex": "a".repeat(64),
        "has_thumbnail": false
    });
    let (_, created) = presign_with_key(&harness.app, &token, key, body.clone()).await?;
    let media_id = Uuid::parse_str(
        created["media_id"]
            .as_str()
            .ok_or_else(|| "missing media_id".to_owned())?,
    )?;

    // Act 1: READY replays 200 OK
    harness
        .repo
        .mark_ready(media_id, "image/png", 1_024, harness.clock.now_utc())
        .await?;
    let (st_ready, json_ready) = presign_with_key(&harness.app, &token, key, body.clone()).await?;
    assert_eq!(st_ready, StatusCode::OK);
    assert_eq!(json_ready["media_id"], created["media_id"]);

    // Act 2: REVOKED, EXPIRED, and expires_at <= now all return 410 GONE (MEDIA_EXPIRED)
    for status in ["REVOKED", "EXPIRED"] {
        harness.repo.set_status(media_id, status).await;
        let (st, json) = presign_with_key(&harness.app, &token, key, body.clone()).await?;
        assert_eq!(st, StatusCode::GONE);
        assert_eq!(json["error_code"], ErrorCode::MediaExpired.as_str());
    }
    harness.repo.set_status(media_id, "UPLOADING").await;
    harness.clock.advance_secs(15 * 24 * 3600);
    let fresh_token = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let (st_ttl, json_ttl) = presign_with_key(&harness.app, &fresh_token, key, body).await?;
    assert_eq!(st_ttl, StatusCode::GONE);
    assert_eq!(json_ttl["error_code"], ErrorCode::MediaExpired.as_str());
    Ok(())
}

#[tokio::test]
async fn presign_rejects_invalid_idempotency_key_headers_with_400() -> TestResult {
    // Arrange
    let harness = build_local_harness()?;
    let (user_id, conv_id) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.add_member(conv_id, user_id, "MEMBER").await;
    let token = issue_token(&harness.jwt, &harness.clock, user_id)?;
    let today = harness.clock.now_utc().date_naive();
    let body = json!({
        "usage_scope": "MESSAGE", "conversation_id": conv_id, "file_name": "photo.png",
        "declared_size_bytes": 512, "media_kind": "IMAGE", "sha256_hex": "a".repeat(64),
        "has_thumbnail": false
    });

    // Act 1: > 128 chars, whitespace, and non-ASCII bytes -> 400 INVALID_INPUT
    let too_long = "k".repeat(129);
    let (st_long, json_long) = send_authed_with_headers(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        &[("Idempotency-Key", too_long.as_str())],
        Some(body.clone()),
    )
    .await?;
    let (st_space, json_space) = send_authed_with_headers(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        &[("Idempotency-Key", "bad key with space")],
        Some(body.clone()),
    )
    .await?;
    let non_ascii_req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/media/presign-upload")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(
            "Idempotency-Key",
            header::HeaderValue::from_bytes(b"key-\xC3\xA9")?,
        )
        .body(Body::from(body.to_string()))?;
    let non_ascii_resp = harness.app.clone().oneshot(non_ascii_req).await?;
    let st_non_ascii = non_ascii_resp.status();

    // Act 2: exact 128 printable ASCII chars succeeds with 201 CREATED
    let exact_128 = "k".repeat(128);
    let (st_ok, _) = send_authed_with_headers(
        &harness.app,
        Method::POST,
        "/api/v1/media/presign-upload",
        &token,
        &[("Idempotency-Key", exact_128.as_str())],
        Some(body),
    )
    .await?;

    // Assert
    assert_eq!(st_long, StatusCode::BAD_REQUEST);
    assert_eq!(json_long["error_code"], ErrorCode::InvalidInput.as_str());
    assert_eq!(st_space, StatusCode::BAD_REQUEST);
    assert_eq!(json_space["error_code"], ErrorCode::InvalidInput.as_str());
    assert_eq!(st_non_ascii, StatusCode::BAD_REQUEST);
    assert_eq!(st_ok, StatusCode::CREATED);
    assert_eq!(harness.repo.quota_used(user_id, today).await, 512);
    Ok(())
}
