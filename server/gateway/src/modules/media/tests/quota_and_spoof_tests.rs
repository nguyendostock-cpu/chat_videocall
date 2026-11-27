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
    presign_image_with_thumb, send_authed,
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
