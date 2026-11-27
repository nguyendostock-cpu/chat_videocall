//! `LocalFs` media test harness and HTTP request fixtures for `modules::media` unit tests.

use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::FromRef;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{TimeZone, Utc};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tempfile::{TempDir, tempdir};
use tower::ServiceExt as _;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::security::{ACCESS_TOKEN_TTL_SECS, Ed25519JwtCodec};
use chat_common::storage::LocalFsStorage;
use chat_sync_engine::ttl_gc::NoopDiskUsageProbe;

use crate::circuit_breaker::{CircuitBreaker, CircuitBreakerConfig, ExternalService};
use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::session::MokaSessionRevocationCache;

use super::super::{InMemoryMediaRepository, MediaState, router};

pub(super) type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Minimal valid 1x1 PNG header bytes recognized by `infer` as `image/png`.
pub(super) const VALID_PNG_BYTES: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89,
];
/// Minimal valid JPEG SOI + APP0 JFIF header recognized by `infer` as `image/jpeg`.
pub(super) const VALID_JPEG_BYTES: &[u8] = &[
    0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01,
    0x00, 0x01, 0x00, 0x00, 0xFF, 0xD9,
];

#[derive(Clone)]
pub(super) struct TestState {
    pub(super) media: MediaState,
    pub(super) jwt: AuthJwtState,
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

pub(super) struct LocalHarness {
    pub(super) dir: TempDir,
    pub(super) app: Router,
    pub(super) jwt: AuthJwtState,
    pub(super) clock: Arc<FixedClock>,
    pub(super) repo: Arc<InMemoryMediaRepository>,
    pub(super) local_fs: Arc<LocalFsStorage>,
}

pub(super) fn build_local_harness() -> Result<LocalHarness, Box<dyn std::error::Error>> {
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
        dir,
        app,
        jwt,
        clock,
        repo,
        local_fs,
    })
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(super) fn count_part_files(root: &Path) -> Result<usize, std::io::Error> {
    let mut total = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.contains(".part."))
            {
                total += 1;
            }
        }
    }
    Ok(total)
}

pub(super) fn issue_token(
    jwt: &AuthJwtState,
    clock: &FixedClock,
    user_id: Uuid,
) -> Result<String, String> {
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

pub(super) async fn send_authed(
    app: &Router,
    method: Method,
    uri: &str,
    jwt: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    send_authed_with_headers(app, method, uri, jwt, &[], body).await
}

pub(super) async fn send_authed_with_headers(
    app: &Router,
    method: Method,
    uri: &str,
    jwt: &str,
    extra_headers: &[(&str, &str)],
    body: Option<Value>,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {jwt}"));
    for (name, val) in extra_headers {
        builder = builder.header(*name, *val);
    }
    let payload = match body {
        Some(v) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    read_json(app.clone().oneshot(builder.body(payload)?).await?).await
}

pub(super) async fn presign_image_with_thumb(
    app: &Router,
    jwt: &str,
    conv_id: Uuid,
    main_len: u64,
    thumb_len: u64,
) -> Result<Uuid, Box<dyn std::error::Error>> {
    presign_image_with_thumb_hashes(
        app,
        jwt,
        conv_id,
        main_len,
        &"d".repeat(64),
        thumb_len,
        None,
    )
    .await
}

pub(super) async fn presign_image_with_thumb_hashes(
    app: &Router,
    jwt: &str,
    conv_id: Uuid,
    main_len: u64,
    main_sha256: &str,
    thumb_len: u64,
    thumb_sha256: Option<&str>,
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
            "sha256_hex": main_sha256,
            "width": 1,
            "height": 1,
            "has_thumbnail": true,
            "thumbnail_size_bytes": thumb_len,
            "thumbnail_sha256_hex": thumb_sha256
        })),
    )
    .await?;
    assert_eq!(st, StatusCode::CREATED);
    let id_str = json["media_id"]
        .as_str()
        .ok_or_else(|| "missing media_id".to_owned())?;
    Ok(Uuid::parse_str(id_str)?)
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
