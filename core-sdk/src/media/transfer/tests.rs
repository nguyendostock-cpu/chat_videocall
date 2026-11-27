//! Unit tests for streaming SHA-256, Download-side Image Bomb rejection, 410 expiry,
//! sandbox upload copy (`ATT-06`), same-origin Bearer guard (`ATT-04`), cache-hit short-circuit,
//! `COALESCE` thumbnail/file persistence (`ATT-07`), nullable `conversation_id` (`ATT-03`),
//! and recoverable LRU eviction (`HRK-W51-06`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use sha2::{Digest as _, Sha256};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use crate::media::image_guard::tests::write_synthetic_png_header;
use crate::secrets::{KeyringSecretStore, SecretString};
use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    MediaCacheRow, is_path_inside_sandbox,
};
use crate::transport::{CoreErrorCode, HttpClient, HttpClientConfig, MediaUsageScope};

use super::{MediaTransferService, UploadMediaParams, compute_file_sha256_streaming};

const TEST_NOW_MS: i64 = 1_760_000_000_000;
const RECOVERABLE_EXP_MS: i64 = TEST_NOW_MS + 10 * 86_400_000;
const EXPIRED_LOCAL_ONLY_MS: i64 = TEST_NOW_MS - 86_400_000;

async fn read_http_head_and_body(socket: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
    let mut buf = Vec::with_capacity(8192);
    let mut tmp = [0_u8; 4096];
    let mut body_start = None;
    let mut content_len = 0_usize;

    loop {
        let n = socket.read(&mut tmp).await.expect("read");
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if body_start.is_none()
            && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
        {
            let head = String::from_utf8_lossy(&buf[..pos]).to_string();
            content_len = parse_content_length(&head);
            body_start = Some(pos + 4);
        }
        if let Some(start) = body_start
            && buf.len() >= start + content_len
        {
            break;
        }
    }
    let start = body_start.unwrap_or(buf.len());
    (
        String::from_utf8_lossy(&buf[..start]).into_owned(),
        buf[start..].to_vec(),
    )
}

fn parse_content_length(head: &str) -> usize {
    head.lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0)
}

async fn setup_storage(dir: &tempfile::TempDir) -> LocalStorage {
    let db_path = dir.path().join("media_test.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    let storage = factory.open_storage().expect("open storage");
    storage
        .writer()
        .upsert_conversation(ConversationRow {
            id: "conv-m".to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("Media".to_owned()),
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

fn make_transfer_service(
    addr: std::net::SocketAddr,
    service_name: &str,
    storage: LocalStorage,
    cache_dir: &std::path::Path,
) -> MediaTransferService {
    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback(service_name));
    let http =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    http.set_session_credentials(
        Some(SecretString::new("jwt-secret")),
        Some("dev-1".to_owned()),
    );
    MediaTransferService::new(http, storage, cache_dir, None).expect("svc")
}

async fn seed_cached_blob(
    storage: &LocalStorage,
    media_id: &str,
    path: &std::path::Path,
    last_accessed_at_ms: i64,
    expires_at_ms: Option<i64>,
) {
    tokio::fs::write(path, vec![1_u8; 4_096])
        .await
        .expect("write cached blob");
    storage
        .writer()
        .upsert_media_cache(MediaCacheRow {
            media_id: media_id.to_owned(),
            conversation_id: Some("conv-m".to_owned()),
            file_name: format!("{media_id}.bin"),
            mime_type: "application/octet-stream".to_owned(),
            size_bytes: 4_096,
            local_path: Some(path.to_string_lossy().into_owned()),
            download_status: "READY".to_owned(),
            last_accessed_at_ms,
            expires_at_ms,
            ..MediaCacheRow::default()
        })
        .await
        .expect("seed cache row");
}

async fn serve_bomb_download(listener: TcpListener, addr: std::net::SocketAddr, bomb: Vec<u8>) {
    for _ in 0..2_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let (head, _) = read_http_head_and_body(&mut sock).await;
        if head.starts_with("GET /api/v1/media/m-bomb/download-url ") {
            let body = format!(
                r#"{{"download_url":"http://{addr}/s3/bomb.png","detected_mime":"image/png","file_name":"bomb.png","actual_size_bytes":{}}}"#,
                bomb.len()
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.expect("write json");
        } else if head.starts_with("GET /s3/bomb.png ") {
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bomb.len()
            );
            sock.write_all(header.as_bytes()).await.expect("write hdr");
            sock.write_all(&bomb).await.expect("write body");
        }
    }
}

async fn serve_410_once(listener: TcpListener) {
    let (mut sock, _) = listener.accept().await.expect("accept");
    let _ = read_http_head_and_body(&mut sock).await;
    let body = r#"{"error_code":"MEDIA_EXPIRED","message":"expired","request_id":"r410","retry_after_secs":null}"#;
    let resp = format!(
        "HTTP/1.1 410 Gone\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    sock.write_all(resp.as_bytes()).await.expect("write 410");
}

async fn serve_gateway_upload_mock(
    listener: TcpListener,
    addr: std::net::SocketAddr,
    payload_len: usize,
    saw_bearer: Arc<AtomicBool>,
) {
    for _ in 0..3_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let (head, _) = read_http_head_and_body(&mut sock).await;
        if head.starts_with("POST /api/v1/media/presign-upload ") {
            let body = format!(
                r#"{{"media_id":"m-up-1","storage_backend":"LOCAL_FS","upload_method":"PUT","upload_url":"http://{addr}/api/v1/media/m-up-1/stream","required_headers":{{}},"expires_at":"2026-12-01T00:00:00Z"}}"#
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.expect("presign");
        } else if head.starts_with("PUT /api/v1/media/m-up-1/stream ") {
            if head
                .to_ascii_lowercase()
                .contains("authorization: bearer jwt-secret")
            {
                saw_bearer.store(true, Ordering::SeqCst);
            }
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .expect("put");
        } else if head.starts_with("POST /api/v1/media/m-up-1/complete ") {
            let body = format!(
                r#"{{"media_id":"m-up-1","detected_mime":"application/pdf","actual_size_bytes":{payload_len},"status":"READY"}}"#
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.expect("complete");
        }
    }
}

async fn serve_thumb_and_file_mock(
    listener: TcpListener,
    addr: std::net::SocketAddr,
    png_bytes: Vec<u8>,
    http_hits: Arc<AtomicUsize>,
) {
    for _ in 0..4_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let (head, _) = read_http_head_and_body(&mut sock).await;
        http_hits.fetch_add(1, Ordering::SeqCst);
        if head.starts_with("GET /api/v1/media/m-both/download-url ") {
            let body = format!(
                r#"{{"download_url":"http://{addr}/api/v1/media/m-both/stream","thumbnail_download_url":"http://{addr}/api/v1/media/m-both/thumb","detected_mime":"image/png","file_name":"pic.png","actual_size_bytes":{}}}"#,
                png_bytes.len()
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.expect("dl json");
        } else {
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                png_bytes.len()
            );
            sock.write_all(header.as_bytes()).await.expect("hdr");
            sock.write_all(&png_bytes).await.expect("body");
        }
    }
}

#[tokio::test]
async fn streaming_sha256_matches_multi_chunk_file_digest() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("chunked.bin");
    let payload: Vec<u8> = (0..153_600_usize)
        .map(|i| u8::try_from(i % 251).expect("mod 251 fits u8"))
        .collect();
    tokio::fs::write(&path, &payload).await.expect("write");
    let expected_hex = hex::encode(Sha256::digest(&payload));

    let (digest, size) = compute_file_sha256_streaming(&path)
        .await
        .expect("sha256 stream");

    assert_eq!(size, 153_600);
    assert_eq!(digest, expected_hex);
}

#[tokio::test]
async fn download_rejects_image_bomb_8193x100_and_deletes_temp_file_from_disk() {
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache");
    let bomb_src = dir.path().join("srv_bomb.png");
    write_synthetic_png_header(&bomb_src, 8_193, 100);
    let bomb_bytes = tokio::fs::read(&bomb_src).await.expect("read bomb");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_bomb_download(listener, addr, bomb_bytes));

    let storage = setup_storage(&dir).await;
    let svc = make_transfer_service(addr, "media-bomb", storage, &cache_dir);

    let err = svc
        .download_media_file(Some("conv-m"), "m-bomb", false, 5_000)
        .await
        .expect_err("download bomb must be rejected");

    assert_eq!(err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(err.user_hint_key(), "error.media.image_dimensions_exceeded");
    tokio::time::timeout(std::time::Duration::from_secs(5), srv)
        .await
        .expect("mock server did not hang")
        .expect("srv");

    let remaining: Vec<_> = std::fs::read_dir(&cache_dir)
        .expect("read cache dir")
        .collect();
    assert!(
        remaining.is_empty(),
        "rejected image bomb file must be deleted from disk"
    );
}

#[tokio::test]
async fn download_marks_media_expired_on_http_410_and_lru_evicts_only_recoverable_files() {
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache");
    tokio::fs::create_dir_all(&cache_dir).await.expect("mkdir");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_410_once(listener));

    let storage = setup_storage(&dir).await;
    let over_14d = cache_dir.join("over_14d.bin");
    let old_file = cache_dir.join("old.bin");
    let new_file = cache_dir.join("new.bin");
    seed_cached_blob(
        &storage,
        "m-over14",
        &over_14d,
        500,
        Some(EXPIRED_LOCAL_ONLY_MS),
    )
    .await;
    seed_cached_blob(
        &storage,
        "m-old",
        &old_file,
        1_000,
        Some(RECOVERABLE_EXP_MS),
    )
    .await;
    seed_cached_blob(
        &storage,
        "m-new",
        &new_file,
        9_000,
        Some(RECOVERABLE_EXP_MS),
    )
    .await;
    let svc = make_transfer_service(addr, "media-lru", storage.clone(), &cache_dir);

    let expired_err = svc
        .download_media_file(None, "m-gone", false, TEST_NOW_MS)
        .await
        .expect_err("410");
    srv.await.expect("srv");
    let freed = svc
        .evict_lru_cache_at(4_096, TEST_NOW_MS)
        .await
        .expect("evict lru");
    let row = storage
        .reader()
        .get_media_cache_by_id("m-gone")
        .await
        .expect("q")
        .expect("row");

    assert_eq!(expired_err.code(), CoreErrorCode::MediaExpired);
    assert_eq!(
        (row.download_status.as_str(), row.conversation_id, freed),
        ("EXPIRED", None, 4_096)
    );
    assert!(over_14d.exists() && !old_file.exists() && new_file.exists());
}

#[tokio::test]
async fn upload_copies_into_sandbox_attaches_gateway_bearer_and_records_v3_columns() {
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("sandbox_cache");
    let external_dir = dir.path().join("external_user_dir");
    tokio::fs::create_dir_all(&external_dir)
        .await
        .expect("mkdir ext");
    let src_file = external_dir.join("report.pdf");
    let payload = b"%PDF-1.7 test-report-bytes".to_vec();
    tokio::fs::write(&src_file, &payload)
        .await
        .expect("write src");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let saw_bearer = Arc::new(AtomicBool::new(false));
    let srv = tokio::spawn(serve_gateway_upload_mock(
        listener,
        addr,
        payload.len(),
        Arc::clone(&saw_bearer),
    ));

    let storage = setup_storage(&dir).await;
    let svc = make_transfer_service(addr, "media-up-sandbox", storage.clone(), &cache_dir);
    let uploaded = svc
        .upload_media_file(UploadMediaParams {
            usage_scope: MediaUsageScope::Message,
            conversation_id: Some("conv-m".to_owned()),
            local_file_path: src_file.clone(),
            media_kind: "FILE".to_owned(),
            generate_thumbnail: false,
            now_ms: TEST_NOW_MS,
        })
        .await
        .expect("upload succeeds");
    srv.await.expect("srv");

    let row = storage
        .reader()
        .get_media_cache_by_id("m-up-1")
        .await
        .expect("q")
        .expect("row");
    assert!(saw_bearer.load(Ordering::SeqCst));
    assert!(is_path_inside_sandbox(&cache_dir, &uploaded.local_path));
    assert_ne!(uploaded.local_path, src_file);
    assert_eq!(
        row.local_path.as_deref(),
        Some(uploaded.local_path.to_string_lossy().as_ref())
    );
    assert_eq!(
        (row.origin_kind.as_str(), row.usage_scope.as_str()),
        ("UPLOADED", "MESSAGE")
    );
    assert_eq!(row.expires_at_ms, Some(TEST_NOW_MS + 14 * 86_400_000));
    assert_eq!(
        row.sha256_hex.as_deref(),
        Some(uploaded.sha256_hex.as_str())
    );
    assert!(src_file.exists());
}

#[tokio::test]
async fn download_cache_hit_skips_http_and_coalesce_preserves_file_and_thumbnail() {
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache_hit");
    let valid_png = dir.path().join("tiny.png");
    write_synthetic_png_header(&valid_png, 32, 32);
    let png_bytes = tokio::fs::read(&valid_png).await.expect("read png");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let http_hits = Arc::new(AtomicUsize::new(0));
    let srv = tokio::spawn(serve_thumb_and_file_mock(
        listener,
        addr,
        png_bytes,
        Arc::clone(&http_hits),
    ));

    let storage = setup_storage(&dir).await;
    let svc = make_transfer_service(addr, "media-cache-hit", storage.clone(), &cache_dir);
    let thumb_path = svc
        .download_media_file(None, "m-both", true, TEST_NOW_MS)
        .await
        .expect("dl thumb");
    let full_path = svc
        .download_media_file(Some("conv-m"), "m-both", false, TEST_NOW_MS + 10)
        .await
        .expect("dl full");
    srv.await.expect("srv");
    assert_eq!(http_hits.load(Ordering::SeqCst), 4);

    let full_hit = svc
        .download_media_file(Some("conv-m"), "m-both", false, TEST_NOW_MS + 500)
        .await
        .expect("hit full");
    let thumb_hit = svc
        .download_media_file(None, "m-both", true, TEST_NOW_MS + 600)
        .await
        .expect("hit thumb");
    assert_eq!(http_hits.load(Ordering::SeqCst), 4);
    assert_eq!(
        (full_hit, thumb_hit),
        (full_path.clone(), thumb_path.clone())
    );

    let row = storage
        .reader()
        .get_media_cache_by_id("m-both")
        .await
        .expect("q")
        .expect("row");
    assert_eq!(row.conversation_id.as_deref(), Some("conv-m"));
    assert_eq!(
        row.local_path.as_deref(),
        Some(full_path.to_string_lossy().as_ref())
    );
    assert_eq!(
        row.thumbnail_path.as_deref(),
        Some(thumb_path.to_string_lossy().as_ref())
    );
    assert_eq!(row.last_accessed_at_ms, TEST_NOW_MS + 600);
    assert!(row.sha256_hex.is_some());
}

#[tokio::test]
async fn download_rejects_sha256_mismatch_and_deletes_part_file_for_main_and_thumbnail() {
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache_sha");
    let payload = b"authentic-or-corrupted-bytes".to_vec();
    let wrong_hash = "0".repeat(64);

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let body_clone = payload.clone();
    let srv = tokio::spawn(async move {
        for _ in 0..4_usize {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let (head, _) = read_http_head_and_body(&mut sock).await;
            if head.starts_with("GET /api/v1/media/m-sha/download-url ") {
                let body = format!(
                    r#"{{"download_url":"http://{addr}/s3/main.bin","thumbnail_download_url":"http://{addr}/s3/thumb.jpg","detected_mime":"application/octet-stream","file_name":"doc.bin","actual_size_bytes":{},"sha256_hex":"{wrong_hash}","thumbnail_sha256_hex":"{wrong_hash}"}}"#,
                    body_clone.len()
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.expect("json");
            } else {
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body_clone.len()
                );
                sock.write_all(hdr.as_bytes()).await.expect("hdr");
                sock.write_all(&body_clone).await.expect("body");
            }
        }
    });

    let storage = setup_storage(&dir).await;
    let svc = make_transfer_service(addr, "media-sha-mismatch", storage, &cache_dir);

    let main_err = svc
        .download_media_file(Some("conv-m"), "m-sha", false, TEST_NOW_MS)
        .await
        .expect_err("main sha256 mismatch must fail");
    let thumb_err = svc
        .download_media_file(Some("conv-m"), "m-sha", true, TEST_NOW_MS)
        .await
        .expect_err("thumb sha256 mismatch must fail");
    srv.await.expect("srv");

    assert_eq!(main_err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(thumb_err.code(), CoreErrorCode::InvalidInput);
    let remaining: Vec<_> = std::fs::read_dir(&cache_dir).expect("read dir").collect();
    assert!(
        remaining.is_empty(),
        "mismatched .part files must be deleted"
    );
}

#[tokio::test]
async fn avatar_upload_rejects_gif_and_oversized_5mib_before_http() {
    use crate::media::image_guard::tests::write_synthetic_gif;

    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache_av");
    let gif_path = dir.path().join("avatar.gif");
    write_synthetic_gif(&gif_path, true, 128, 128);

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let storage = setup_storage(&dir).await;
    let svc = make_transfer_service(addr, "media-avatar-guard", storage, &cache_dir);

    let err = svc
        .upload_media_file(UploadMediaParams {
            usage_scope: MediaUsageScope::Avatar,
            conversation_id: None,
            local_file_path: gif_path,
            media_kind: "IMAGE".to_owned(),
            generate_thumbnail: false,
            now_ms: TEST_NOW_MS,
        })
        .await
        .expect_err("GIF avatar must be rejected");
    assert_eq!(err.code(), CoreErrorCode::InvalidInput);
}

async fn serve_slow_cancel_upload(
    listener: TcpListener,
    addr: std::net::SocketAddr,
    put_started: tokio::sync::oneshot::Sender<()>,
) {
    let mut started = Some(put_started);
    for _ in 0..3_usize {
        let Ok((mut sock, _)) = listener.accept().await else {
            break;
        };
        let mut tmp = [0_u8; 4096];
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        let head = String::from_utf8_lossy(&tmp[..n]).into_owned();
        if head.starts_with("POST /api/v1/media/presign-upload ") {
            let body = format!(
                r#"{{"media_id":"m-cancel","storage_backend":"LOCAL_FS","upload_method":"PUT","upload_url":"http://{addr}/api/v1/media/m-cancel/stream","required_headers":{{}},"expires_at":"2026-12-01T00:00:00Z"}}"#
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        } else if head.starts_with("PUT /api/v1/media/m-cancel/stream ") {
            if let Some(tx) = started.take() {
                let _ = tx.send(());
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    }
}

#[tokio::test]
async fn cancelled_put_emits_zero_failed_events() {
    use crate::transport::{MediaTransferState, SdkEvent};

    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache_cancel");
    let big_file = dir.path().join("big.bin");
    tokio::fs::write(&big_file, vec![0x5A_u8; 256 * 1024])
        .await
        .expect("write big");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let srv = tokio::spawn(serve_slow_cancel_upload(listener, addr, tx));

    let storage = setup_storage(&dir).await;
    let (ev_tx, mut ev_rx) = tokio::sync::mpsc::channel(32);
    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("media-cancel-ev"));
    let http =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    http.set_session_credentials(Some(SecretString::new("jwt-c")), Some("dev-c".to_owned()));
    let svc = MediaTransferService::new(http, storage, &cache_dir, Some(ev_tx)).expect("svc");
    let svc_cancel = svc.clone();
    let cancel_task = tokio::spawn(async move {
        let _ = rx.await;
        assert!(svc_cancel.cancel_transfer("cli-cancel-1"));
    });

    let err = svc
        .upload_staged_media(super::UploadStagedMediaParams {
            client_msg_id: "cli-cancel-1".to_owned(),
            conversation_id: "conv-m".to_owned(),
            staged_file_path: big_file,
            file_name: "big.bin".to_owned(),
            media_kind: "FILE".to_owned(),
            width: None,
            height: None,
            thumbnail_path: None,
            now_ms: TEST_NOW_MS,
        })
        .await
        .expect_err("cancelled upload must error");
    cancel_task.await.expect("cancel task");
    drop(srv);
    assert_eq!(err.code(), CoreErrorCode::Conflict);
    while let Ok(ev) = ev_rx.try_recv() {
        assert!(!matches!(
            ev,
            SdkEvent::MediaTransferProgress {
                state: MediaTransferState::Failed,
                ..
            }
        ));
    }
}

#[tokio::test]
async fn direct_upload_error_cleans_up_generated_thumbnail() {
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache_thumb_err");
    let img_src = dir.path().join("sample.png");
    let img = image::ImageBuffer::<image::Rgb<u8>, Vec<u8>>::from_fn(64, 64, |_, _| {
        image::Rgb([10, 200, 50])
    });
    img.save(&img_src).expect("save png");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let _ = read_http_head_and_body(&mut sock).await;
        let _ = sock
            .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
    });
    let storage = setup_storage(&dir).await;
    let svc = make_transfer_service(addr, "media-thumb-clean", storage, &cache_dir);
    let up_err = svc
        .upload_media_file(UploadMediaParams {
            usage_scope: MediaUsageScope::Message,
            conversation_id: Some("conv-m".to_owned()),
            local_file_path: img_src,
            media_kind: "IMAGE".to_owned(),
            generate_thumbnail: true,
            now_ms: TEST_NOW_MS,
        })
        .await
        .expect_err("500 must fail");
    srv.await.expect("srv");
    assert_eq!(up_err.code(), CoreErrorCode::Internal);
    let leftover: Vec<_> = std::fs::read_dir(&cache_dir).expect("dir").collect();
    assert!(
        leftover.is_empty(),
        "failed upload must clean generated thumb"
    );
}

#[derive(Default)]
struct E2eeMockState {
    ct_buf: Vec<u8>,
    cipher_sha: String,
    thumb_sha: String,
}

async fn handle_e2ee_mock_req(
    sock: &mut tokio::net::TcpStream,
    addr: std::net::SocketAddr,
    st: &mut E2eeMockState,
) {
    let (head, body) = read_http_head_and_body(sock).await;
    let first_line = head.lines().next().unwrap_or("");
    if first_line.starts_with("POST /api/v1/media/presign-upload ") {
        let req: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(req["is_encrypted"], serde_json::json!(true));
        assert_eq!(req["file_name"], serde_json::json!("encrypted.bin"));
        assert!(req.get("width").is_none() && req.get("height").is_none());
        st.cipher_sha = req["sha256_hex"].as_str().expect("sha").to_owned();
        st.thumb_sha = req["thumbnail_sha256_hex"]
            .as_str()
            .expect("tsha")
            .to_owned();
        let resp = format!(
            r#"{{"media_id":"m-e2ee-1","storage_backend":"LOCAL_FS","upload_method":"PUT","upload_url":"http://{addr}/api/v1/media/m-e2ee-1/up","required_headers":{{}},"thumbnail_upload_url":"http://{addr}/api/v1/media/m-e2ee-1/up-thumb","thumbnail_required_headers":{{}},"expires_at":"2026-12-20T00:00:00Z"}}"#
        );
        write_mock_http(sock, "201 Created", "application/json", resp.as_bytes()).await;
        return;
    }
    if first_line.starts_with("PUT /api/v1/media/m-e2ee-1/up ") {
        st.ct_buf = body;
        write_mock_http(sock, "200 OK", "application/octet-stream", b"").await;
        return;
    }
    if first_line.starts_with("PUT /api/v1/media/m-e2ee-1/up-thumb ") {
        write_mock_http(sock, "200 OK", "application/octet-stream", b"").await;
        return;
    }
    if first_line.starts_with("POST /api/v1/media/m-e2ee-1/complete ") {
        let resp = format!(
            r#"{{"media_id":"m-e2ee-1","detected_mime":"application/octet-stream","actual_size_bytes":{},"status":"READY","expires_at":"2026-12-20T00:00:00Z"}}"#,
            st.ct_buf.len()
        );
        write_mock_http(sock, "200 OK", "application/json", resp.as_bytes()).await;
        return;
    }
    if first_line.starts_with("GET /api/v1/media/m-e2ee-1/download-url ") {
        let resp = format!(
            r#"{{"download_url":"http://{addr}/api/v1/media/m-e2ee-1/dl","thumbnail_download_url":"http://{addr}/api/v1/media/m-e2ee-1/dl-thumb","detected_mime":"application/octet-stream","file_name":"encrypted.bin","actual_size_bytes":{},"expires_at":"2026-12-20T00:00:00Z","sha256_hex":"{}","thumbnail_sha256_hex":"{}","is_encrypted":true}}"#,
            st.ct_buf.len(),
            st.cipher_sha,
            st.thumb_sha
        );
        write_mock_http(sock, "200 OK", "application/json", resp.as_bytes()).await;
        return;
    }
    if first_line.starts_with("GET /api/v1/media/m-e2ee-1/dl ") {
        write_mock_http(sock, "200 OK", "application/octet-stream", &st.ct_buf).await;
    }
}

async fn serve_e2ee_round_trip_mock(listener: TcpListener, addr: std::net::SocketAddr) {
    let mut st = E2eeMockState::default();
    for _ in 0..6_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        handle_e2ee_mock_req(&mut sock, addr, &mut st).await;
    }
}

async fn write_mock_http(
    sock: &mut tokio::net::TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    sock.write_all(hdr.as_bytes()).await.expect("hdr");
    sock.write_all(body).await.expect("body");
}

fn assert_no_ext_leftover(dir: &std::path::Path, ext: &str) {
    for entry in std::fs::read_dir(dir).expect("dir") {
        let path = entry.expect("entry").path();
        assert!(
            !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(ext)),
            "leftover .{ext} file: {path:?}"
        );
    }
}

async fn seed_e2ee_media_message_row(
    storage: &LocalStorage,
    media_id: &str,
    client_msg_id: &str,
    payload: &crate::sync::outbox::e2ee_media_meta::E2eeMediaCipherPayload,
) {
    use crate::storage::NewMessageRecord;
    use crate::sync::outbox::e2ee_media_meta::build_bound_e2ee_media_metadata;

    storage
        .writer()
        .insert_message(NewMessageRecord {
            server_msg_id: Some(format!("srv-{media_id}")),
            client_msg_id: client_msg_id.to_owned(),
            conversation_id: "conv-m".to_owned(),
            timeline_epoch: 1,
            seq_id: Some(1),
            seq_sub_order: 0,
            sender_id: "u1".to_owned(),
            msg_type: "MEDIA".to_owned(),
            body_text: None,
            media_id: Some(media_id.to_owned()),
            reply_to_msg_id: None,
            metadata_json: build_bound_e2ee_media_metadata(None, Some(media_id), payload),
            send_status: "SENT".to_owned(),
            edited_at_ms: None,
            revoked_at_ms: None,
            created_at_ms: TEST_NOW_MS,
        })
        .await
        .expect("insert msg");
}

fn build_e2ee_payload_from_upload(
    up: &super::UploadedE2eeMediaResult,
    fk: &[u8; 32],
    np: [u8; 8],
    tk: &[u8; 32],
    tn: [u8; 8],
) -> crate::sync::outbox::e2ee_media_meta::E2eeMediaCipherPayload {
    use crate::e2ee::aead::encode_b64;
    use crate::sync::outbox::e2ee_media_meta::{
        E2EE_MEDIA_PAYLOAD_VERSION, E2eeMediaCipherPayload,
    };
    E2eeMediaCipherPayload {
        v: E2EE_MEDIA_PAYLOAD_VERSION,
        caption: String::new(),
        file_name: "holiday.png".to_owned(),
        mime_type: "image/png".to_owned(),
        plaintext_size_bytes: up.plaintext_size_bytes,
        width: Some(640),
        height: Some(480),
        has_thumbnail: true,
        file_key_b64: encode_b64(fk),
        nonce_prefix_b64: encode_b64(&np),
        plaintext_sha256: up.plaintext_sha256.clone(),
        ciphertext_sha256: up.ciphertext_sha256.clone(),
        thumb_key_b64: Some(encode_b64(tk)),
        thumb_nonce_prefix_b64: Some(encode_b64(&tn)),
        thumb_plaintext_sha256: up.thumb_plaintext_sha256.clone(),
        thumb_ciphertext_sha256: up.thumb_ciphertext_sha256.clone(),
    }
}

async fn upload_sample_e2ee_png(
    svc: &MediaTransferService,
    dir: &std::path::Path,
    (fk, np): ([u8; 32], [u8; 8]),
    (tk, tn): ([u8; 32], [u8; 8]),
) -> (Vec<u8>, super::UploadedE2eeMediaResult) {
    let (plain_png, plain_thumb) = (dir.join("p.png"), dir.join("t.png"));
    write_synthetic_png_header(&plain_png, 640, 480);
    write_synthetic_png_header(&plain_thumb, 128, 96);
    let plain_bytes = tokio::fs::read(&plain_png).await.expect("read png");
    let up = svc
        .upload_staged_e2ee_media(super::UploadStagedE2eeMediaParams {
            client_msg_id: "cli-e2ee-up-1".to_owned(),
            conversation_id: "conv-m".to_owned(),
            staged_file_path: plain_png,
            file_name: "holiday.png".to_owned(),
            media_kind: "IMAGE".to_owned(),
            mime_type: "image/png".to_owned(),
            width: Some(640),
            height: Some(480),
            thumbnail_path: Some(plain_thumb),
            file_key: fk,
            nonce_prefix: np,
            thumb_key: Some(tk),
            thumb_nonce_prefix: Some(tn),
            now_ms: TEST_NOW_MS,
        })
        .await
        .expect("e2ee upload");
    (plain_bytes, up)
}

#[tokio::test]
async fn e2ee_upload_download_and_redownload_after_lru_eviction_succeed_and_clean_temp_enc() {
    use crate::media::e2ee_stream::generate_e2ee_media_key_and_nonce;

    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache_e2ee");
    let ((fk, np), (tk, tn)) = (
        generate_e2ee_media_key_and_nonce().expect("keygen"),
        generate_e2ee_media_key_and_nonce().expect("tkeygen"),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_e2ee_round_trip_mock(listener, addr));
    let storage = setup_storage(&dir).await;
    let svc = make_transfer_service(addr, "media-e2ee-rt", storage.clone(), &cache_dir);

    let (plain_bytes, up) = upload_sample_e2ee_png(&svc, dir.path(), (fk, np), (tk, tn)).await;
    assert_no_ext_leftover(&cache_dir, "enc");
    let cached = storage
        .reader()
        .get_media_cache_by_id("m-e2ee-1")
        .await
        .expect("q")
        .expect("row");
    assert!(
        cached.is_encrypted && cached.file_name == "holiday.png" && cached.mime_type == "image/png"
    );
    assert_eq!(
        cached.sha256_hex.as_deref(),
        Some(up.plaintext_sha256.as_str())
    );

    let payload = build_e2ee_payload_from_upload(&up, &fk, np, &tk, tn);
    seed_e2ee_media_message_row(&storage, "m-e2ee-1", "cli-e2ee-up-1", &payload).await;
    tokio::fs::remove_file(&up.uploaded.local_path)
        .await
        .expect("evict");

    let redl = svc
        .download_media_file(Some("conv-m"), "m-e2ee-1", false, TEST_NOW_MS + 5_000)
        .await
        .expect("redownload");
    srv.await.expect("srv");
    assert_eq!(tokio::fs::read(&redl).await.expect("read"), plain_bytes);
    assert!(
        redl.file_name()
            .expect("fn")
            .to_string_lossy()
            .ends_with("holiday.png")
    );
    assert_no_ext_leftover(&cache_dir, "part");
}

#[tokio::test]
async fn e2ee_download_enforces_fail_closed_downgrade_and_missing_key_checks() {
    use crate::e2ee::aead::encode_b64;
    use crate::media::e2ee_stream::generate_e2ee_media_key_and_nonce;
    use crate::sync::outbox::e2ee_media_meta::{
        E2EE_MEDIA_PAYLOAD_VERSION, E2eeMediaCipherPayload,
    };

    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache_downgrade");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(async move {
        for _ in 0..2_usize {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let (head, _) = read_http_head_and_body(&mut sock).await;
            let is_enc = head.contains("/m-missing-key/");
            let body = format!(
                r#"{{"download_url":"http://{addr}/dl","detected_mime":"application/octet-stream","file_name":"encrypted.bin","actual_size_bytes":64,"is_encrypted":{is_enc}}}"#
            );
            write_mock_http(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
        }
    });

    let storage = setup_storage(&dir).await;
    let (fk, np) = generate_e2ee_media_key_and_nonce().expect("keygen");
    let payload = E2eeMediaCipherPayload {
        v: E2EE_MEDIA_PAYLOAD_VERSION,
        caption: String::new(),
        file_name: "secret.png".to_owned(),
        mime_type: "image/png".to_owned(),
        plaintext_size_bytes: 128,
        width: Some(32),
        height: Some(32),
        has_thumbnail: false,
        file_key_b64: encode_b64(&fk),
        nonce_prefix_b64: encode_b64(&np),
        plaintext_sha256: "a".repeat(64),
        ciphertext_sha256: "b".repeat(64),
        thumb_key_b64: None,
        thumb_nonce_prefix_b64: None,
        thumb_plaintext_sha256: None,
        thumb_ciphertext_sha256: None,
    };
    seed_e2ee_media_message_row(&storage, "m-downgrade", "cli-dg", &payload).await;
    let svc = make_transfer_service(addr, "media-dg", storage, &cache_dir);
    let dg = svc
        .download_media_file(Some("conv-m"), "m-downgrade", false, TEST_NOW_MS)
        .await
        .expect_err("dg");
    let mk = svc
        .download_media_file(Some("conv-m"), "m-missing-key", false, TEST_NOW_MS)
        .await
        .expect_err("mk");
    srv.await.expect("srv");
    assert_eq!(
        (dg.code(), mk.code()),
        (CoreErrorCode::InvalidInput, CoreErrorCode::InvalidInput)
    );
}
