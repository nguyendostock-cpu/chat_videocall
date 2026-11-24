//! Unit tests for streaming SHA-256, Download-side Image Bomb rejection, 410 expiry & LRU cache.

use std::sync::Arc;

use sha2::{Digest as _, Sha256};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use crate::media::image_guard::tests::write_synthetic_png_header;
use crate::secrets::{KeyringSecretStore, SecretString};
use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    MediaCacheRow,
};
use crate::transport::{CoreErrorCode, HttpClient, HttpClientConfig};

use super::{MediaTransferService, compute_file_sha256_streaming};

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
    http.set_session_credentials(Some(SecretString::new("jwt")), Some("dev-1".to_owned()));
    MediaTransferService::new(http, storage, cache_dir, None).expect("svc")
}

async fn seed_cached_blob(
    storage: &LocalStorage,
    media_id: &str,
    path: &std::path::Path,
    last_accessed_at_ms: i64,
) {
    tokio::fs::write(path, vec![1_u8; 4_096])
        .await
        .expect("write cached blob");
    storage
        .writer()
        .upsert_media_cache(MediaCacheRow {
            media_id: media_id.to_owned(),
            conversation_id: "conv-m".to_owned(),
            file_name: format!("{media_id}.bin"),
            mime_type: "application/octet-stream".to_owned(),
            size_bytes: 4_096,
            width: None,
            height: None,
            local_path: Some(path.to_string_lossy().into_owned()),
            thumbnail_path: None,
            download_status: "READY".to_owned(),
            last_accessed_at_ms,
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

#[tokio::test]
async fn streaming_sha256_matches_multi_chunk_file_digest() {
    // Arrange: 150 KiB (> 2 chunks of 64 KiB)
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("chunked.bin");
    let payload: Vec<u8> = (0..153_600_usize)
        .map(|i| u8::try_from(i % 251).expect("mod 251 fits u8"))
        .collect();
    tokio::fs::write(&path, &payload).await.expect("write");
    let expected_hex = hex::encode(Sha256::digest(&payload));

    // Act
    let (digest, size) = compute_file_sha256_streaming(&path)
        .await
        .expect("sha256 stream");

    // Assert
    assert_eq!(size, 153_600);
    assert_eq!(digest, expected_hex);
}

#[tokio::test]
async fn download_rejects_image_bomb_8193x100_and_deletes_temp_file_from_disk() {
    // Arrange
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

    // Act
    let err = svc
        .download_media_file("conv-m", "m-bomb", false, 5_000)
        .await
        .expect_err("download bomb must be rejected");

    // Assert error reason before joining mock server so transport failures aren't masked by srv hang.
    assert_eq!(err.code(), CoreErrorCode::InvalidInput);
    assert_eq!(err.user_hint_key(), "error.media.image_dimensions_exceeded");
    tokio::time::timeout(std::time::Duration::from_secs(5), srv)
        .await
        .expect("mock server did not hang")
        .expect("srv");

    // Assert: rejected AND cache_dir contains zero lingering files!
    let remaining: Vec<_> = std::fs::read_dir(&cache_dir)
        .expect("read cache dir")
        .collect();
    assert!(
        remaining.is_empty(),
        "rejected image bomb file must be deleted from disk"
    );
}

#[tokio::test]
async fn download_marks_media_expired_on_http_410_and_lru_evicts_oldest_files() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache");
    tokio::fs::create_dir_all(&cache_dir).await.expect("mkdir");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let _ = read_http_head_and_body(&mut sock).await;
        let body = r#"{"error_code":"MEDIA_EXPIRED","message":"expired","request_id":"r410","retry_after_secs":null}"#;
        let resp = format!(
            "HTTP/1.1 410 Gone\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(resp.as_bytes()).await.expect("write 410");
    });

    let storage = setup_storage(&dir).await;
    let old_file = cache_dir.join("old.bin");
    let new_file = cache_dir.join("new.bin");
    seed_cached_blob(&storage, "m-old", &old_file, 1_000).await;
    seed_cached_blob(&storage, "m-new", &new_file, 9_000).await;
    let svc = make_transfer_service(addr, "media-lru", storage.clone(), &cache_dir);

    // Act
    let expired_err = svc
        .download_media_file("conv-m", "m-gone", false, 5_000)
        .await
        .expect_err("410 must error");
    srv.await.expect("srv");
    let freed = svc.evict_lru_cache(4_096).await.expect("evict lru");

    let expired_status: String = storage
        .reader()
        .execute(|conn| {
            let s: String = conn.query_row(
                "SELECT download_status FROM media_cache WHERE media_id = 'm-gone'",
                [],
                |r| r.get(0),
            )?;
            Ok(s)
        })
        .await
        .expect("query expired status");

    // Assert
    assert_eq!(expired_err.code(), CoreErrorCode::MediaExpired);
    assert_eq!(expired_status, "EXPIRED");
    assert_eq!(freed, 4_096);
    assert!(!old_file.exists(), "oldest cached file must be evicted");
    assert!(new_file.exists(), "newer cached file must be retained");
}
