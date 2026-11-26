//! Unit & abuse-case tests for `HRK-W51B-01`, `HRK-W51B-02`, `MED-W51B-02` (media ID validation,
//! redirect blocking `Policy::none()`, authoritative server `expires_at`, and thumbnail dimension
//! preservation).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::DateTime;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use crate::media::image_guard::tests::write_synthetic_png_header;
use crate::secrets::{KeyringSecretStore, SecretString};
use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
};
use crate::transport::{CoreErrorCode, HttpClient, HttpClientConfig, MediaUsageScope};

use super::{MAX_MEDIA_ID_LEN, resolve_usage_scope_and_expiry, validate_media_id};
use crate::media::transfer::{MESSAGE_MEDIA_TTL_MS, MediaTransferService, UploadMediaParams};

const TEST_NOW_MS: i64 = 1_760_000_000_000;

async fn setup_storage(dir: &tempfile::TempDir) -> LocalStorage {
    let db_path = dir.path().join("val_test.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    let storage = factory.open_storage().expect("open storage");
    storage
        .writer()
        .upsert_conversation(ConversationRow {
            id: "conv-val".to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("Val".to_owned()),
            avatar_media_id: None,
            my_role: "MEMBER".to_owned(),
            current_epoch: 1,
            server_head_seq: 0,
            last_read_seq_id: 0,
            unread_count: 0,
            muted_until_ms: None,
            last_message_preview: None,
            last_message_at_ms: Some(1_000),
            updated_at_ms: 1_000,
        })
        .await
        .expect("upsert conv");
    storage
}

fn make_service(
    addr: std::net::SocketAddr,
    service_name: &str,
    storage: LocalStorage,
    cache_dir: &std::path::Path,
) -> (HttpClient, MediaTransferService) {
    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback(service_name));
    let http =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    http.set_session_credentials(
        Some(SecretString::new("jwt-secret-token")),
        Some("dev-1".to_owned()),
    );
    let svc = MediaTransferService::new(http.clone(), storage, cache_dir, None).expect("svc");
    (http, svc)
}

async fn read_req_head(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0_u8; 2048];
    loop {
        let n = sock.read(&mut tmp).await.expect("read");
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[test]
fn validate_media_id_accepts_strict_charset_and_rejects_traversal_and_encodings() {
    // Arrange
    let max_valid = "a".repeat(MAX_MEDIA_ID_LEN);
    let too_long = "a".repeat(MAX_MEDIA_ID_LEN + 1);
    let valid_cases = [
        "a",
        "m-1_ABC9",
        "0193a8b2-c4d5-7e6f-8a9b-0c1d2e3f4a5b",
        &max_valid,
    ];
    let invalid_cases = [
        "",
        &too_long,
        "../evil",
        "..\\evil",
        "%2e%2e",
        "%2E%2E%2Fsecret",
        "m-1/sub",
        "m-1\\sub",
        "m-1?foo=bar",
        "m-1#frag",
        "m 1",
        "m\0null",
        "m.ext",
    ];

    // Act & Assert
    for id in valid_cases {
        assert!(validate_media_id(id).is_ok(), "expected valid: {id}");
    }
    for id in invalid_cases {
        let err = validate_media_id(id).expect_err(&format!("must reject: {id:?}"));
        assert_eq!(err.code(), CoreErrorCode::InvalidInput);
    }
}

#[test]
fn resolve_usage_scope_and_expiry_honors_server_rfc3339_even_without_conversation_id() {
    // Arrange
    let rfc3339 = "2026-12-10T00:00:00Z";
    let expected_ms = DateTime::parse_from_rfc3339(rfc3339)
        .expect("parse")
        .timestamp_millis();

    // Act
    let pre_sync_msg = resolve_usage_scope_and_expiry(Some(rfc3339), None, TEST_NOW_MS);
    let fallback_msg = resolve_usage_scope_and_expiry(None, Some("conv-1"), TEST_NOW_MS);
    let empty_server_with_conv =
        resolve_usage_scope_and_expiry(Some("  "), Some("conv-1"), TEST_NOW_MS);
    let avatar_none = resolve_usage_scope_and_expiry(None, None, TEST_NOW_MS);
    let avatar_empty = resolve_usage_scope_and_expiry(Some(""), None, TEST_NOW_MS);

    // Assert
    assert_eq!(pre_sync_msg, ("MESSAGE".to_owned(), Some(expected_ms)));
    assert_eq!(
        fallback_msg,
        (
            "MESSAGE".to_owned(),
            Some(TEST_NOW_MS.saturating_add(MESSAGE_MEDIA_TTL_MS))
        )
    );
    assert_eq!(
        empty_server_with_conv,
        (
            "MESSAGE".to_owned(),
            Some(TEST_NOW_MS.saturating_add(MESSAGE_MEDIA_TTL_MS))
        )
    );
    assert_eq!(avatar_none, ("AVATAR".to_owned(), None));
    assert_eq!(avatar_empty, ("AVATAR".to_owned(), None));
}

#[tokio::test]
async fn malicious_media_id_rejected_across_download_http_and_cancel_with_zero_http_hits() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let storage = setup_storage(&dir).await;
    let (http, svc) = make_service(addr, "media-val-reject", storage, &cache_dir);

    // Act & Assert
    for bad in ["../escape", "%2e%2e", "a/b", ""] {
        let dl_err = svc
            .download_media_file(Some("conv-val"), bad, false, TEST_NOW_MS)
            .await
            .expect_err("download must reject");
        assert_eq!(dl_err.code(), CoreErrorCode::InvalidInput);

        let url_err = http
            .get_media_download_url(bad)
            .await
            .expect_err("download-url must reject");
        assert_eq!(url_err.code(), CoreErrorCode::InvalidInput);

        let comp_err = http
            .complete_media_upload(bad)
            .await
            .expect_err("complete must reject");
        assert_eq!(comp_err.code(), CoreErrorCode::InvalidInput);

        assert!(!svc.cancel_transfer(bad));
    }
    assert!(!cache_dir.exists());
}

async fn serve_302_redirect_gateway(
    gw_listener: TcpListener,
    gw_addr: std::net::SocketAddr,
    evil_addr: std::net::SocketAddr,
) {
    for _ in 0..3_usize {
        let Ok(Ok((mut sock, _))) =
            tokio::time::timeout(std::time::Duration::from_secs(3), gw_listener.accept()).await
        else {
            break;
        };
        let head = read_req_head(&mut sock).await;
        if head.starts_with("GET /api/v1/media/m-redir/download-url ") {
            let body = format!(
                r#"{{"download_url":"http://{gw_addr}/api/v1/media/m-redir/stream","detected_mime":"application/octet-stream","file_name":"a.bin","actual_size_bytes":4}}"#
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.expect("write json");
        } else if head.starts_with("GET /api/v1/media/m-redir/stream ")
            || head.starts_with("GET /api/v1/media/m-api-redir/download-url ")
        {
            let resp = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://{evil_addr}/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            sock.write_all(resp.as_bytes()).await.expect("write 302");
        }
    }
}

#[tokio::test]
async fn policy_none_blocks_302_redirect_and_never_leaks_authorization_to_attacker() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("redir_cache");
    let gw_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind gw");
    let gw_addr = gw_listener.local_addr().expect("gw addr");
    let evil_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind evil");
    let evil_addr = evil_listener.local_addr().expect("evil addr");
    let evil_hits = Arc::new(AtomicUsize::new(0));

    let evil_hits_c = Arc::clone(&evil_hits);
    let evil_task = tokio::spawn(async move {
        if let Ok(Ok((mut sock, _))) = tokio::time::timeout(
            std::time::Duration::from_millis(500),
            evil_listener.accept(),
        )
        .await
        {
            evil_hits_c.fetch_add(1, Ordering::SeqCst);
            let _ = read_req_head(&mut sock).await;
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
        }
    });
    let gw_task = tokio::spawn(serve_302_redirect_gateway(gw_listener, gw_addr, evil_addr));

    let storage = setup_storage(&dir).await;
    let (http, svc) = make_service(gw_addr, "media-no-redir", storage, &cache_dir);

    // Act
    let stream_err = svc
        .download_media_file(Some("conv-val"), "m-redir", false, TEST_NOW_MS)
        .await
        .expect_err("302 stream redirect must fail");
    let api_err = http
        .get_media_download_url("m-api-redir")
        .await
        .expect_err("302 REST redirect must fail");

    gw_task.await.expect("gw");
    evil_task.await.expect("evil");

    // Assert
    assert_ne!(stream_err.code(), CoreErrorCode::InvalidInput);
    assert_ne!(api_err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(evil_hits.load(Ordering::SeqCst), 0);
}

async fn serve_image_and_thumb_with_expiry(
    listener: TcpListener,
    addr: std::net::SocketAddr,
    full_bytes: Vec<u8>,
    thumb_bytes: Vec<u8>,
    server_exp: &'static str,
) {
    let full_len = full_bytes.len();
    for _ in 0..4_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let head = read_req_head(&mut sock).await;
        if head.starts_with("GET /api/v1/media/m-img/download-url ") {
            let body = format!(
                r#"{{"download_url":"http://{addr}/api/v1/media/m-img/stream","thumbnail_download_url":"http://{addr}/api/v1/media/m-img/thumb","detected_mime":"image/png","file_name":"photo.png","actual_size_bytes":{full_len},"expires_at":"{server_exp}"}}"#
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.expect("write json");
        } else if head.starts_with("GET /api/v1/media/m-img/stream ") {
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                full_bytes.len()
            );
            sock.write_all(hdr.as_bytes()).await.expect("hdr");
            sock.write_all(&full_bytes).await.expect("body");
        } else if head.starts_with("GET /api/v1/media/m-img/thumb ") {
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                thumb_bytes.len()
            );
            sock.write_all(hdr.as_bytes()).await.expect("hdr");
            sock.write_all(&thumb_bytes).await.expect("body");
        }
    }
}

#[tokio::test]
async fn download_preserves_server_expires_at_and_original_dimensions_across_thumbnail() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("dims_cache");
    let full_png = dir.path().join("full.png");
    let thumb_png = dir.path().join("thumb.png");
    write_synthetic_png_header(&full_png, 640, 480);
    write_synthetic_png_header(&thumb_png, 64, 48);
    let full_bytes = tokio::fs::read(&full_png).await.expect("read full");
    let thumb_bytes = tokio::fs::read(&thumb_png).await.expect("read thumb");
    let server_exp = "2026-12-10T00:00:00Z";
    let expected_exp_ms = DateTime::parse_from_rfc3339(server_exp)
        .expect("parse")
        .timestamp_millis();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_image_and_thumb_with_expiry(
        listener,
        addr,
        full_bytes,
        thumb_bytes,
        server_exp,
    ));

    let storage = setup_storage(&dir).await;
    let (_http, svc) = make_service(addr, "media-dims-exp", storage.clone(), &cache_dir);

    // Act: download full image first with conversation_id = None, then thumbnail
    let _ = svc
        .download_media_file(None, "m-img", false, TEST_NOW_MS)
        .await
        .expect("dl full");
    let _ = svc
        .download_media_file(None, "m-img", true, TEST_NOW_MS + 100)
        .await
        .expect("dl thumb");
    srv.await.expect("srv");

    // Assert: server expires_at sets MESSAGE scope + exact expiry, and thumbnail keeps 640x480
    let row = storage
        .reader()
        .get_media_cache_by_id("m-img")
        .await
        .expect("q")
        .expect("row");
    assert_eq!(row.usage_scope, "MESSAGE");
    assert_eq!(row.expires_at_ms, Some(expected_exp_ms));
    assert_eq!((row.width, row.height), (Some(640), Some(480)));
    assert!(row.local_path.is_some() && row.thumbnail_path.is_some());
}

#[tokio::test]
async fn upload_rejects_malicious_server_presign_media_id() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("up_bad_cache");
    let src_file = dir.path().join("doc.pdf");
    tokio::fs::write(&src_file, b"%PDF-1.7 body")
        .await
        .expect("write");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let _ = read_req_head(&mut sock).await;
        let body = format!(
            r#"{{"media_id":"../escape","storage_backend":"LOCAL_FS","upload_method":"PUT","upload_url":"http://{addr}/api/v1/media/x/stream","required_headers":{{}},"expires_at":"2026-12-01T00:00:00Z"}}"#
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(resp.as_bytes()).await.expect("write");
    });

    let storage = setup_storage(&dir).await;
    let (_http, svc) = make_service(addr, "media-up-bad-id", storage, &cache_dir);

    // Act
    let err = svc
        .upload_media_file(UploadMediaParams {
            usage_scope: MediaUsageScope::Message,
            conversation_id: Some("conv-val".to_owned()),
            local_file_path: src_file,
            media_kind: "FILE".to_owned(),
            generate_thumbnail: false,
            now_ms: TEST_NOW_MS,
        })
        .await
        .expect_err("malicious presign media_id must be rejected");
    srv.await.expect("srv");

    // Assert
    assert_eq!(err.code(), CoreErrorCode::InvalidInput);
}
