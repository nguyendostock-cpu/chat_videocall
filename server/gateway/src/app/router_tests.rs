use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use chrono::{TimeZone, Utc};
use futures_util::stream;
use sha2::{Digest as _, Sha256};
use sqlx::postgres::PgPoolOptions;
use tempfile::TempDir;
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::error::AppError;
use chat_common::security::ACCESS_TOKEN_TTL_SECS;
use chat_common::storage::{LocalFsStorage, StorageBackendKind};
use chat_sync_engine::ttl_gc::DiskUsageProbe;

use crate::modules::media::{
    InMemoryMediaRepository, MediaKindDto, MediaRepository as _, MediaUsageScope, NewMediaObject,
};
use crate::state::{AppState, GatewayConfig};

use super::{DEFAULT_JSON_BODY_BYTES, MAX_HTTP_BODY_BYTES, build_http_router};

#[derive(Debug)]
struct LowDiskProbe;

impl DiskUsageProbe for LowDiskProbe {
    fn media_disk_usage_pct(&self) -> Result<f64, AppError> {
        Ok(10.0)
    }
}

async fn make_router_test_state(
    media_dir: PathBuf,
) -> (AppState, Uuid, String, Arc<InMemoryMediaRepository>) {
    let pool = PgPoolOptions::new()
        .connect_lazy("postgres://chat_app:pass@127.0.0.1:15432/chat_videocall")
        .expect("lazy pool");
    let cfg = GatewayConfig::for_testing(
        "postgres://chat_app:pass@127.0.0.1:15432/chat_videocall",
        media_dir.clone(),
    );
    let now = Utc.with_ymd_and_hms(2026, 11, 23, 12, 0, 0).unwrap();
    let clock = Arc::new(FixedClock::new(now));
    let mut state = AppState::build_with_clock(pool, &cfg, clock, false)
        .await
        .expect("build state");

    let user_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let token = state
        .jwt
        .jwt_codec
        .issue_access_token(
            user_id,
            device_id,
            1,
            now.timestamp(),
            ACCESS_TOKEN_TTL_SECS,
        )
        .unwrap()
        .expose()
        .clone();

    let media_repo = Arc::new(InMemoryMediaRepository::new());
    state.media.repo = Arc::clone(&media_repo) as Arc<dyn crate::modules::media::MediaRepository>;
    state.media.local_fs = Some(Arc::new(LocalFsStorage::new(
        media_dir,
        cfg.public_base_url,
    )));
    state.media.disk_probe = Arc::new(LowDiskProbe);

    (state, user_id, token, media_repo)
}

fn json_body_of_exact_len(total_len: usize) -> Vec<u8> {
    let prefix = br#"{"identifier":""#;
    let suffix = br#"","password":"p","device_name":"d","platform":"LINUX","app_version":"1"}"#;
    let pad_len = total_len.saturating_sub(prefix.len() + suffix.len());
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(prefix);
    out.resize(prefix.len() + pad_len, b'a');
    out.extend_from_slice(suffix);
    out
}

async fn assert_all_targets_return_413(
    app: &axum::Router,
    token: &str,
    targets: &[(&str, String)],
    oversized_json: &[u8],
) {
    for (method, path) in targets {
        let req = Request::builder()
            .method(*method)
            .uri(path.as_str())
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(oversized_json.to_vec()))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "expected 413 for oversized body on {path}"
        );

        let cl_req = Request::builder()
            .method(*method)
            .uri(path.as_str())
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::CONTENT_LENGTH,
                (DEFAULT_JSON_BODY_BYTES + 1).to_string(),
            )
            .body(Body::from("{}"))
            .unwrap();
        let cl_resp = app.clone().oneshot(cl_req).await.unwrap();
        assert_eq!(
            cl_resp.status(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "expected 413 for Content-Length > 64 KiB on {path}"
        );

        let chunk = bytes::Bytes::from(oversized_json.to_vec());
        let chunk_stream = stream::once(async move { Ok::<_, std::io::Error>(chunk) });
        let stream_req = Request::builder()
            .method(*method)
            .uri(path.as_str())
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from_stream(chunk_stream))
            .unwrap();
        let stream_resp = app.clone().oneshot(stream_req).await.unwrap();
        assert_eq!(
            stream_resp.status(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "expected 413 for streaming body > 64 KiB on {path}"
        );
    }
}

#[tokio::test]
async fn sec_g2_m01_json_routes_reject_payloads_and_content_length_over_64_kib() {
    // Arrange
    let dir = TempDir::new().unwrap();
    let (state, _uid, token, _repo) = make_router_test_state(dir.path().to_path_buf()).await;
    let app = build_http_router(state);
    assert_eq!(DEFAULT_JSON_BODY_BYTES, 64 * 1024);

    let oversized_json = json_body_of_exact_len(DEFAULT_JSON_BODY_BYTES + 1);
    let conv_id = Uuid::now_v7();
    let json_targets = [
        ("POST", "/api/v1/auth/login".to_owned()),
        ("POST", "/api/v1/reports".to_owned()),
        ("POST", "/api/v1/conversations".to_owned()),
        ("POST", "/api/v1/media/presign-upload".to_owned()),
        ("POST", format!("/api/v1/calls/{conv_id}/sfu-token")),
    ];

    // Act & Assert
    assert_all_targets_return_413(&app, &token, &json_targets, &oversized_json).await;
}

#[tokio::test]
async fn sec_g2_m01_upload_stream_accepts_128_kib_and_rejects_over_26_mib() {
    // Arrange
    let dir = TempDir::new().unwrap();
    let (state, user_id, token, media_repo) =
        make_router_test_state(dir.path().to_path_buf()).await;
    let app = build_http_router(state);
    assert_eq!(MAX_HTTP_BODY_BYTES, 26 * 1024 * 1024);

    let media_id = Uuid::now_v7();
    let payload_128_kib = vec![0xAB_u8; 128 * 1024];
    media_repo
        .insert_media_object(&NewMediaObject {
            id: media_id,
            usage_scope: MediaUsageScope::Avatar,
            conversation_id: None,
            uploader_id: user_id,
            storage_backend: StorageBackendKind::LocalFs,
            object_key: format!("avatar/{user_id}/{media_id}"),
            thumbnail_object_key: None,
            file_name: "clip.png".to_owned(),
            declared_size_bytes: payload_128_kib.len() as u64,
            sha256_hex: hex::encode(Sha256::digest(&payload_128_kib)),
            thumbnail_sha256_hex: None,
            media_kind: MediaKindDto::Image,
            width: Some(512),
            height: Some(512),
            expires_at: None,
            created_at: Utc::now(),
            idempotency_key: None,
            is_encrypted: false,
        })
        .await
        .unwrap();

    // Act 1: 128 KiB (> 64 KiB JSON limit!) succeeds with 200 OK on upload-stream
    let ok_req = Request::builder()
        .method("PUT")
        .uri(format!("/api/v1/media/{media_id}/upload-stream"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_LENGTH, payload_128_kib.len().to_string())
        .body(Body::from(payload_128_kib))
        .unwrap();
    let ok_resp = app.clone().oneshot(ok_req).await.unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);

    // Act 2: > 26 MiB Content-Length and body are rejected with 413 Payload Too Large
    let over_cap = MAX_HTTP_BODY_BYTES + 1;
    let too_big_cl = Request::builder()
        .method("PUT")
        .uri(format!("/api/v1/media/{media_id}/upload-stream"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_LENGTH, over_cap.to_string())
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(too_big_cl).await.unwrap().status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );

    let too_big_body = Request::builder()
        .method("PUT")
        .uri(format!("/api/v1/media/{media_id}/upload-stream"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(vec![0_u8; over_cap]))
        .unwrap();
    let resp = app.oneshot(too_big_body).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
}
