//! Stage 3 Round 1 remediation tests for `media/transfer/`:
//! - E2EE thumbnail decrypt (`0` `MediaTransferProgress` + distinct `_thumb.jpg` + dims preserved)
//! - `< 14d` LRU eviction + re-download of both thumbnail and main E2EE media
//! - E2EE room fail-closed rejection of unencrypted download (`SEC-W53-H01`)
//! - Dangerous filename extension rejection before cache finalization (`SEC-W53-H02`)
//! - `Debug` redaction on `UploadStagedE2eeMediaParams` and `PartSpec` (`SEC-W53-M02`).

use std::sync::Arc;

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use zeroize::Zeroize as _;

use crate::e2ee::aead::encode_b64;
use crate::media::e2ee_stream::generate_e2ee_media_key_and_nonce;
use crate::media::image_guard::tests::write_synthetic_png_header;
use crate::secrets::{KeyringSecretStore, SecretString};
use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    NewMessageRecord,
};
use crate::sync::outbox::e2ee_media_meta::{
    E2EE_MEDIA_PAYLOAD_VERSION, E2eeMediaCipherPayload, build_bound_e2ee_media_metadata,
};
use crate::transport::{CoreErrorCode, HttpClient, HttpClientConfig, MediaTransferState, SdkEvent};

use super::download_e2ee_helpers::PartSpec;
use super::{MediaTransferService, UploadStagedE2eeMediaParams, UploadedE2eeMediaResult};

const NOW_MS: i64 = 1_760_000_000_000;

async fn read_req(sock: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
    let (mut buf, mut tmp) = (Vec::with_capacity(4096), [0_u8; 4096]);
    let (mut body_start, mut content_len) = (None, 0_usize);
    loop {
        let n = sock.read(&mut tmp).await.expect("read");
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if body_start.is_none()
            && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
        {
            let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
            content_len = head
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            body_start = Some(pos + 4);
        }
        if let Some(s) = body_start
            && buf.len() >= s + content_len
        {
            break;
        }
    }
    let s = body_start.unwrap_or(buf.len());
    (
        String::from_utf8_lossy(&buf[..s]).into_owned(),
        buf[s..].to_vec(),
    )
}

async fn write_http(sock: &mut tokio::net::TcpStream, status: &str, ct: &str, body: &[u8]) {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    sock.write_all(hdr.as_bytes()).await.expect("hdr");
    sock.write_all(body).await.expect("body");
}

async fn setup_env(
    addr: std::net::SocketAddr,
    dir: &std::path::Path,
) -> (
    LocalStorage,
    MediaTransferService,
    tokio::sync::mpsc::Receiver<SdkEvent>,
) {
    let storage = DbConnectionFactory::new(DbConfig::new(
        dir.join("e2ee_rem.db"),
        DeviceMemoryProfile::Desktop,
    ))
    .open_storage()
    .expect("storage");
    storage
        .writer()
        .upsert_conversation(ConversationRow {
            id: "conv-e2ee".to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("E2EE".to_owned()),
            avatar_media_id: None,
            my_role: "OWNER".to_owned(),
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
        .expect("conv");
    let (ev_tx, ev_rx) = tokio::sync::mpsc::channel(64);
    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("e2ee-rem"));
    let http =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    http.set_session_credentials(Some(SecretString::new("jwt-r1")), Some("dev-1".to_owned()));
    let svc = MediaTransferService::new(http, storage.clone(), dir.join("cache"), Some(ev_tx))
        .expect("s");
    (storage, svc, ev_rx)
}

#[derive(Default)]
struct FullE2eeMock {
    main_ct: Vec<u8>,
    thumb_ct: Vec<u8>,
    main_sha: String,
    thumb_sha: String,
}

async fn handle_mock_upload(
    sock: &mut tokio::net::TcpStream,
    addr: std::net::SocketAddr,
    st: &mut FullE2eeMock,
    line: &str,
    body: Vec<u8>,
) -> bool {
    if line.starts_with("POST /api/v1/media/presign-upload ") {
        let j: serde_json::Value = serde_json::from_slice(&body).expect("json");
        st.main_sha = j["sha256_hex"].as_str().expect("msha").to_owned();
        st.thumb_sha = j["thumbnail_sha256_hex"].as_str().expect("tsha").to_owned();
        let resp = format!(
            r#"{{"media_id":"m-e2ee-t1","storage_backend":"LOCAL_FS","upload_method":"PUT","upload_url":"http://{addr}/up-main","required_headers":{{}},"thumbnail_upload_url":"http://{addr}/up-thumb","thumbnail_required_headers":{{}},"expires_at":"2026-12-20T00:00:00Z"}}"#
        );
        write_http(sock, "201 Created", "application/json", resp.as_bytes()).await;
        return true;
    }
    if line.starts_with("PUT /up-main ") {
        st.main_ct = body;
        write_http(sock, "200 OK", "application/octet-stream", b"").await;
        return true;
    }
    if line.starts_with("PUT /up-thumb ") {
        st.thumb_ct = body;
        write_http(sock, "200 OK", "application/octet-stream", b"").await;
        return true;
    }
    if line.starts_with("POST /api/v1/media/m-e2ee-t1/complete ") {
        let resp = format!(
            r#"{{"media_id":"m-e2ee-t1","detected_mime":"application/octet-stream","actual_size_bytes":{},"status":"READY","expires_at":"2026-12-20T00:00:00Z"}}"#,
            st.main_ct.len()
        );
        write_http(sock, "200 OK", "application/json", resp.as_bytes()).await;
        return true;
    }
    false
}

async fn handle_mock_step(
    sock: &mut tokio::net::TcpStream,
    addr: std::net::SocketAddr,
    st: &mut FullE2eeMock,
) {
    let (head, body) = read_req(sock).await;
    let line = head.lines().next().unwrap_or("");
    if handle_mock_upload(sock, addr, st, line, body).await {
        return;
    }
    if line.starts_with("GET /api/v1/media/m-e2ee-t1/download-url ") {
        let resp = format!(
            r#"{{"download_url":"http://{addr}/dl-main","thumbnail_download_url":"http://{addr}/dl-thumb","detected_mime":"application/octet-stream","file_name":"encrypted.bin","actual_size_bytes":{},"expires_at":"2026-12-20T00:00:00Z","sha256_hex":"{}","thumbnail_sha256_hex":"{}","is_encrypted":true}}"#,
            st.main_ct.len(),
            st.main_sha,
            st.thumb_sha
        );
        write_http(sock, "200 OK", "application/json", resp.as_bytes()).await;
    } else if line.starts_with("GET /dl-main ") {
        write_http(sock, "200 OK", "application/octet-stream", &st.main_ct).await;
    } else if line.starts_with("GET /dl-thumb ") {
        write_http(sock, "200 OK", "application/octet-stream", &st.thumb_ct).await;
    }
}

async fn serve_thumb_and_main_mock(
    listener: TcpListener,
    addr: std::net::SocketAddr,
    requests: usize,
) {
    let mut st = FullE2eeMock::default();
    for _ in 0..requests {
        let (mut sock, _) = listener.accept().await.expect("accept");
        handle_mock_step(&mut sock, addr, &mut st).await;
    }
}

fn drain_progress_events(rx: &mut tokio::sync::mpsc::Receiver<SdkEvent>) -> Vec<SdkEvent> {
    let mut out = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, SdkEvent::MediaTransferProgress { .. }) {
            out.push(ev);
        }
    }
    out
}

fn payload_from_up(
    up: &UploadedE2eeMediaResult,
    (fk, np): (&[u8; 32], [u8; 8]),
    (tk, tn): (&[u8; 32], [u8; 8]),
    file_name: &str,
) -> E2eeMediaCipherPayload {
    E2eeMediaCipherPayload {
        v: E2EE_MEDIA_PAYLOAD_VERSION,
        caption: String::new(),
        file_name: file_name.to_owned(),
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

async fn seed_msg_with_payload(
    storage: &LocalStorage,
    seq: i64,
    media_id: &str,
    payload: &E2eeMediaCipherPayload,
) {
    storage
        .writer()
        .insert_message(NewMessageRecord {
            server_msg_id: Some(format!("srv-{media_id}")),
            client_msg_id: format!("cli-{media_id}"),
            conversation_id: "conv-e2ee".to_owned(),
            timeline_epoch: 1,
            seq_id: Some(seq),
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
            created_at_ms: NOW_MS,
        })
        .await
        .expect("insert msg");
}

async fn upload_and_seed_thumb_fixture(
    storage: &LocalStorage,
    svc: &MediaTransferService,
    dir: &std::path::Path,
) -> (Vec<u8>, Vec<u8>) {
    let ((fk, np), (tk, tn)) = (
        generate_e2ee_media_key_and_nonce().expect("k1"),
        generate_e2ee_media_key_and_nonce().expect("k2"),
    );
    let (plain_main, plain_thumb) = (dir.join("m.png"), dir.join("t.png"));
    write_synthetic_png_header(&plain_main, 640, 480);
    write_synthetic_png_header(&plain_thumb, 128, 96);
    let main_bytes = tokio::fs::read(&plain_main).await.expect("rm");
    let thumb_bytes = tokio::fs::read(&plain_thumb).await.expect("rt");

    let up = svc
        .upload_staged_e2ee_media(UploadStagedE2eeMediaParams {
            client_msg_id: "cli-t1".to_owned(),
            conversation_id: "conv-e2ee".to_owned(),
            staged_file_path: plain_main,
            file_name: "sunset.png".to_owned(),
            media_kind: "IMAGE".to_owned(),
            mime_type: "image/png".to_owned(),
            width: Some(640),
            height: Some(480),
            thumbnail_path: Some(plain_thumb),
            file_key: fk,
            nonce_prefix: np,
            thumb_key: Some(tk),
            thumb_nonce_prefix: Some(tn),
            now_ms: NOW_MS,
        })
        .await
        .expect("upload");
    let payload = payload_from_up(&up, (&fk, np), (&tk, tn), "sunset.png");
    seed_msg_with_payload(storage, 1, "m-e2ee-t1", &payload).await;
    let _ = storage
        .writer()
        .delete_media_cache_entry("m-e2ee-t1")
        .await
        .expect("del cache");
    let _ = tokio::fs::remove_file(&up.uploaded.local_path).await;
    (main_bytes, thumb_bytes)
}

async fn assert_evict_and_redownload_both(
    svc: &MediaTransferService,
    ev_rx: &mut tokio::sync::mpsc::Receiver<SdkEvent>,
    thumb_path: &std::path::Path,
    main_path: &std::path::Path,
    thumb_bytes: &[u8],
    main_bytes: &[u8],
) {
    assert!(
        svc.evict_lru_cache_at(10_000, NOW_MS + 3_000)
            .await
            .expect("evict")
            > 0
    );
    assert!(!thumb_path.exists() && !main_path.exists());

    let redl_thumb = svc
        .download_media_file(Some("conv-e2ee"), "m-e2ee-t1", true, NOW_MS + 4_000)
        .await
        .expect("redl thumb");
    assert!(drain_progress_events(ev_rx).is_empty());
    assert_eq!(
        tokio::fs::read(&redl_thumb).await.expect("read"),
        thumb_bytes
    );

    let redl_main = svc
        .download_media_file(Some("conv-e2ee"), "m-e2ee-t1", false, NOW_MS + 5_000)
        .await
        .expect("redl main");
    assert_eq!(tokio::fs::read(&redl_main).await.expect("read"), main_bytes);
}

#[tokio::test]
async fn e2ee_thumb_decrypt_zero_progress_distinct_thumb_jpg_and_redownload_after_14d_eviction() {
    let dir = tempdir().expect("tempdir");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_thumb_and_main_mock(listener, addr, 12));
    let (storage, svc, mut ev_rx) = setup_env(addr, dir.path()).await;
    let (main_bytes, thumb_bytes) = upload_and_seed_thumb_fixture(&storage, &svc, dir.path()).await;
    let _ = drain_progress_events(&mut ev_rx);

    let thumb_path = svc
        .download_media_file(Some("conv-e2ee"), "m-e2ee-t1", true, NOW_MS + 1_000)
        .await
        .expect("thumb dl");
    assert!(drain_progress_events(&mut ev_rx).is_empty());
    assert_eq!(
        thumb_path.file_name().expect("fn").to_string_lossy(),
        "m-e2ee-t1_thumb.jpg"
    );
    assert_eq!(
        tokio::fs::read(&thumb_path).await.expect("read"),
        thumb_bytes
    );
    let after_thumb = storage
        .reader()
        .get_media_cache_by_id("m-e2ee-t1")
        .await
        .expect("q")
        .expect("row");
    assert_eq!(
        (after_thumb.width, after_thumb.height),
        (Some(640), Some(480))
    );

    let main_path = svc
        .download_media_file(Some("conv-e2ee"), "m-e2ee-t1", false, NOW_MS + 2_000)
        .await
        .expect("main dl");
    assert_ne!(main_path, thumb_path);
    assert_eq!(tokio::fs::read(&main_path).await.expect("read"), main_bytes);
    assert!(drain_progress_events(&mut ev_rx).iter().any(|e| matches!(
        e,
        SdkEvent::MediaTransferProgress {
            state: MediaTransferState::Completed,
            ..
        }
    )));

    assert_evict_and_redownload_both(
        &svc,
        &mut ev_rx,
        &thumb_path,
        &main_path,
        &thumb_bytes,
        &main_bytes,
    )
    .await;
    srv.await.expect("srv");
}

#[tokio::test]
async fn e2ee_room_rejects_unencrypted_download_and_dangerous_extension() {
    let dir = tempdir().expect("tempdir");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(async move {
        for _ in 0..2_usize {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let (head, _) = read_req(&mut sock).await;
            let is_enc = head.contains("/m-bad-ext/");
            let body = format!(
                r#"{{"download_url":"http://{addr}/dl","detected_mime":"application/octet-stream","file_name":"encrypted.bin","actual_size_bytes":64,"is_encrypted":{is_enc}}}"#
            );
            write_http(&mut sock, "200 OK", "application/json", body.as_bytes()).await;
        }
    });
    let (storage, svc, _rx) = setup_env(addr, dir.path()).await;
    storage
        .writer()
        .set_local_meta("e2ee_conv:conv-e2ee", "1:0:1")
        .await
        .expect("meta");

    let plain_err = svc
        .download_media_file(Some("conv-e2ee"), "m-plain-in-e2ee", false, NOW_MS)
        .await
        .expect_err("e2ee room must reject unencrypted download");
    assert_eq!(plain_err.code(), CoreErrorCode::InvalidInput);

    let (fk, np) = generate_e2ee_media_key_and_nonce().expect("k");
    let bad_payload = E2eeMediaCipherPayload {
        v: E2EE_MEDIA_PAYLOAD_VERSION,
        caption: String::new(),
        file_name: "invoice.HTML.. ".to_owned(),
        mime_type: "text/plain".to_owned(),
        plaintext_size_bytes: 32,
        width: None,
        height: None,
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
    seed_msg_with_payload(&storage, 2, "m-bad-ext", &bad_payload).await;
    let ext_err = svc
        .download_media_file(Some("conv-e2ee"), "m-bad-ext", false, NOW_MS + 10)
        .await
        .expect_err("dangerous extension must be rejected");
    srv.await.expect("srv");
    assert_eq!(ext_err.code(), CoreErrorCode::InvalidInput);
}

#[test]
fn debug_formatting_redacts_upload_params_and_part_spec_and_zeroizes() {
    let mut params = UploadStagedE2eeMediaParams {
        client_msg_id: "cli-z".to_owned(),
        conversation_id: "conv-z".to_owned(),
        staged_file_path: std::path::PathBuf::from("a.bin"),
        file_name: "a.bin".to_owned(),
        media_kind: "FILE".to_owned(),
        mime_type: "application/octet-stream".to_owned(),
        width: None,
        height: None,
        thumbnail_path: None,
        file_key: [0xAB; 32],
        nonce_prefix: [0xCD; 8],
        thumb_key: Some([0xEF; 32]),
        thumb_nonce_prefix: Some([0x12; 8]),
        now_ms: 1,
    };
    let dbg_params = format!("{params:?}");
    assert!(dbg_params.contains("[REDACTED]"));
    assert!(!dbg_params.contains("171"));
    params.zeroize();
    assert_eq!(params.file_key, [0; 32]);
    assert_eq!(params.nonce_prefix, [0; 8]);

    let mut spec = PartSpec {
        key: [0x5A; 32],
        nonce: [0x3C; 8],
        cipher_sha: "csha",
        plain_sha: "psha",
        max_cipher: 100,
        max_plain: 80,
    };
    let dbg_spec = format!("{spec:?}");
    assert!(dbg_spec.contains("[REDACTED]"));
    assert!(!dbg_spec.contains("90"));
    spec.zeroize();
    assert_eq!(spec.key, [0; 32]);
    assert_eq!(spec.nonce, [0; 8]);
}
