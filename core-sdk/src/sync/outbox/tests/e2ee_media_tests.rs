//! Wave 5.3 `M3` tests for E2EE staged media outbox upload, `E2eeMediaCipherPayload` wire
//! encryption, and Crash Window `(b)` bit-identical deterministic retry (`Idempotency-Key`).

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use crate::e2ee::{E2eeCipherEnvelope, GroupSenderKeyStore, MessageDecryptOutcome};
use crate::media::{MediaTransferService, StageOutboundMediaParams};
use crate::secrets::{KeyringSecretStore, SecretString};
use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
};
use crate::sync::outbox::{
    OutboxDispatcher, OutboxE2eeEncryptor, SEND_STATUS_SENT, StagedOutboundMedia,
};
use crate::transport::{
    BackoffConfig, CoreErrorCode, HttpClient, HttpClientConfig, TransportError, WsTransport,
};

use super::{
    E2EE_MEDIA_PAYLOAD_VERSION, extract_local_e2ee_media_payload, extract_staged_e2ee_media_keys,
    parse_e2ee_media_cipher_payload,
};

#[derive(Debug)]
struct TestE2eeBridge {
    conv_id: String,
    sender: Mutex<GroupSenderKeyStore>,
    receiver: Mutex<GroupSenderKeyStore>,
}

#[async_trait]
impl OutboxE2eeEncryptor for TestE2eeBridge {
    async fn is_e2ee_enabled(&self, conversation_id: &str) -> bool {
        conversation_id == self.conv_id
    }

    async fn encrypt_for_wire(
        &self,
        conversation_id: &str,
        plaintext: &str,
    ) -> Result<Option<Vec<u8>>, TransportError> {
        if conversation_id != self.conv_id {
            return Ok(None);
        }
        let mut guard = self.sender.lock().expect("lock");
        let env = guard
            .encrypt_group_message(conversation_id, plaintext.as_bytes())
            .map_err(|_| TransportError::new(CoreErrorCode::Internal, "encrypt"))?;
        env.encode_bytes()
            .map(Some)
            .map_err(|_| TransportError::new(CoreErrorCode::Internal, "encode"))
    }
}

impl TestE2eeBridge {
    fn decrypt(&self, conv_id: &str, sender_id: &str, raw: &[u8]) -> Option<String> {
        let env = E2eeCipherEnvelope::decode_bytes(raw).ok()?;
        let mut guard = self.receiver.lock().expect("lock");
        match guard.decrypt_group_message(conv_id, sender_id, &env) {
            MessageDecryptOutcome::Decrypted(p) => String::from_utf8(p.expose().clone()).ok(),
            MessageDecryptOutcome::Desync(_) => None,
        }
    }
}

#[derive(Debug, Default)]
struct CaptureWsTransport {
    sent: Mutex<Vec<proto::SendMessageRequest>>,
}

#[async_trait]
impl WsTransport for CaptureWsTransport {
    async fn send_request(
        &self,
        payload: proto::WirePayload,
    ) -> Result<proto::WirePayload, TransportError> {
        let Some(wire_payload::Body::SendMessageRequest(req)) = payload.body else {
            return Err(TransportError::new(CoreErrorCode::InvalidInput, "bad req"));
        };
        self.sent.lock().expect("lock").push(req.clone());
        Ok(proto::WirePayload {
            body: Some(wire_payload::Body::SendMessageAck(proto::SendMessageAck {
                conversation_id: req.conversation_id,
                client_msg_id: req.client_msg_id,
                server_msg_id: "srv-e2ee-media-1".to_owned(),
                timeline_epoch: 1,
                seq_id: 1,
                created_at_ms: 20_000,
                is_duplicate: false,
            })),
        })
    }

    async fn send_fire_and_forget(&self, _: proto::WirePayload) -> Result<(), TransportError> {
        Ok(())
    }
}

async fn read_http_req(sock: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
    let mut buf = Vec::with_capacity(8192);
    let mut tmp = [0_u8; 4096];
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
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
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

async fn write_json(sock: &mut tokio::net::TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    sock.write_all(resp.as_bytes()).await.expect("write");
}

async fn serve_crash_window_b_mock(
    listener: TcpListener,
    addr: std::net::SocketAddr,
    p_cap: Arc<Mutex<Vec<serde_json::Value>>>,
    u_cap: Arc<Mutex<Vec<Vec<u8>>>>,
) {
    let mut complete_calls = 0_usize;
    for _ in 0..6_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let (head, body) = read_http_req(&mut sock).await;
        if head.starts_with("POST /api/v1/media/presign-upload ") {
            assert!(
                head.to_ascii_lowercase()
                    .contains("idempotency-key: cli-e2ee-cw-b")
            );
            p_cap
                .lock()
                .expect("lock")
                .push(serde_json::from_slice(&body).expect("json"));
            let resp = format!(
                r#"{{"media_id":"srv-e2ee-m1","storage_backend":"LOCAL_FS","upload_method":"PUT","upload_url":"http://{addr}/api/v1/media/srv-e2ee-m1/upload-stream","required_headers":{{}},"expires_at":"2026-12-10T00:00:00Z"}}"#
            );
            write_json(&mut sock, "201 Created", &resp).await;
        } else if head.starts_with("PUT /api/v1/media/srv-e2ee-m1/upload-stream ") {
            u_cap.lock().expect("lock").push(body);
            write_json(&mut sock, "200 OK", "").await;
        } else if head.starts_with("POST /api/v1/media/srv-e2ee-m1/complete ") {
            complete_calls += 1;
            if complete_calls == 1 {
                write_json(
                    &mut sock,
                    "503 Service Unavailable",
                    r#"{"error_code":"SERVICE_UNAVAILABLE","message":"cw-b"}"#,
                )
                .await;
            } else {
                write_json(&mut sock, "200 OK", r#"{"media_id":"srv-e2ee-m1","detected_mime":"application/octet-stream","actual_size_bytes":72,"status":"READY","expires_at":"2026-12-10T00:00:00Z"}"#).await;
            }
        }
    }
}

async fn setup_e2ee_outbox_env(
    addr: std::net::SocketAddr,
    dir: &std::path::Path,
) -> (
    LocalStorage,
    MediaTransferService,
    OutboxDispatcher,
    Arc<TestE2eeBridge>,
) {
    let storage = DbConnectionFactory::new(DbConfig::new(
        dir.join("e2ee_outbox.db"),
        DeviceMemoryProfile::Desktop,
    ))
    .open_storage()
    .expect("storage");
    storage
        .writer()
        .upsert_conversation(ConversationRow {
            id: "room-e2ee".to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("Secret Room".to_owned()),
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

    let mut alice = GroupSenderKeyStore::new();
    let dist = alice
        .create_own_sender_key("room-e2ee", "u-alice", "dev-a")
        .expect("sk");
    let mut bob = GroupSenderKeyStore::new();
    bob.import_distribution(&dist).expect("imp");
    let bridge = Arc::new(TestE2eeBridge {
        conv_id: "room-e2ee".to_owned(),
        sender: Mutex::new(alice),
        receiver: Mutex::new(bob),
    });

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback("e2ee-outbox-m3"));
    let http =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    http.set_session_credentials(Some(SecretString::new("jwt-m3")), Some("dev-a".to_owned()));
    let media_svc =
        MediaTransferService::new(http, storage.clone(), dir.join("cache"), None).expect("ms");
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), None)
        .with_media_service(media_svc.clone())
        .with_e2ee_encryptor(Arc::clone(&bridge) as Arc<dyn OutboxE2eeEncryptor>);
    (storage, media_svc, dispatcher, bridge)
}

fn assert_crash_window_b_determinism(
    presigns: &[serde_json::Value],
    puts: &[Vec<u8>],
    sent_req: &proto::SendMessageRequest,
    bridge: &TestE2eeBridge,
) -> super::E2eeMediaCipherPayload {
    assert_eq!((presigns.len(), puts.len()), (2, 2));
    assert_eq!(presigns[0]["is_encrypted"], serde_json::json!(true));
    assert_eq!(presigns[0]["file_name"], serde_json::json!("encrypted.bin"));
    assert!(presigns[0].get("width").is_none() && presigns[0].get("height").is_none());
    assert_eq!(presigns[0]["sha256_hex"], presigns[1]["sha256_hex"]);
    assert_eq!(
        puts[0], puts[1],
        "Crash Window (b) retries must produce bit-identical ciphertext"
    );
    assert_eq!(&puts[0][..4], b"CME1");

    assert_eq!(sent_req.media_id, "srv-e2ee-m1");
    assert!(sent_req.body_text.is_empty());
    let plain_wire = bridge
        .decrypt("room-e2ee", "u-alice", &sent_req.e2ee_ciphertext)
        .expect("decrypt wire");
    let wire_payload = parse_e2ee_media_cipher_payload(&plain_wire).expect("valid v1");
    assert_eq!(wire_payload.v, E2EE_MEDIA_PAYLOAD_VERSION);
    assert_eq!(
        (
            wire_payload.caption.as_str(),
            wire_payload.file_name.as_str()
        ),
        ("Mật khẩu Q4", "secret-plan.pdf")
    );
    wire_payload
}

async fn stage_and_enqueue_e2ee_pdf(
    dir: &std::path::Path,
    media_svc: &MediaTransferService,
    dispatcher: &OutboxDispatcher,
) {
    let src_pdf = dir.join("secret-plan.pdf");
    tokio::fs::write(&src_pdf, b"%PDF-1.7 top-secret-e2ee-document")
        .await
        .expect("pdf");
    let staged = media_svc
        .stage_outbound_media(StageOutboundMediaParams {
            client_msg_id: "cli-e2ee-cw-b".to_owned(),
            conversation_id: "room-e2ee".to_owned(),
            local_file_path: src_pdf,
            preserve_original_quality: false,
            now_ms: 10_000,
        })
        .await
        .expect("stage");
    let _ = dispatcher
        .enqueue_staged_media_message(
            "room-e2ee",
            "u-alice",
            StagedOutboundMedia {
                client_msg_id: "cli-e2ee-cw-b".to_owned(),
                file_name: staged.file_name,
                mime_type: staged.mime_type,
                size_bytes: staged.size_bytes,
                width: 0,
                height: 0,
                has_thumbnail: false,
                staged_file_path: staged.staged_path.to_string_lossy().into_owned(),
            },
            Some("Mật khẩu Q4".to_owned()),
            None,
            10_000,
        )
        .await
        .expect("enqueue");
}

#[tokio::test]
async fn e2ee_staged_media_crash_window_b_retry_produces_bit_identical_ciphertext_and_binds_keys() {
    let dir = tempdir().expect("tempdir");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (p_cap, u_cap) = (
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(Mutex::new(Vec::new())),
    );
    let srv = tokio::spawn(serve_crash_window_b_mock(
        listener,
        addr,
        Arc::clone(&p_cap),
        Arc::clone(&u_cap),
    ));

    let (storage, media_svc, dispatcher, bridge) = setup_e2ee_outbox_env(addr, dir.path()).await;
    stage_and_enqueue_e2ee_pdf(dir.path(), &media_svc, &dispatcher).await;

    let pre = storage
        .reader()
        .get_message_by_client_id("room-e2ee", "cli-e2ee-cw-b")
        .await
        .expect("q")
        .expect("m");
    assert!(extract_staged_e2ee_media_keys(&pre.metadata_json).is_some());

    let ws = CaptureWsTransport::default();
    let r1 = dispatcher
        .drain_ready(&ws, 10_500, 10)
        .await
        .expect("drain 1");
    assert_eq!((r1.sent_count, r1.retry_scheduled_count), (0, 1));
    let r2 = dispatcher
        .drain_ready(&ws, 30_000, 10)
        .await
        .expect("drain 2");
    srv.await.expect("srv");
    assert_eq!(r2.sent_count, 1);

    let wire_payload = {
        let presigns = p_cap.lock().expect("lock");
        let puts = u_cap.lock().expect("lock");
        let sent_req = ws.sent.lock().expect("lock").pop().expect("sent");
        assert_crash_window_b_determinism(&presigns, &puts, &sent_req, &bridge)
    };
    let post = storage
        .reader()
        .get_message_by_client_id("room-e2ee", "cli-e2ee-cw-b")
        .await
        .expect("q")
        .expect("m");
    assert_eq!(post.send_status, SEND_STATUS_SENT);
    let stored = extract_local_e2ee_media_payload(&post.metadata_json).expect("stored");
    assert_eq!(
        (
            stored.ciphertext_sha256.as_str(),
            stored.plaintext_sha256.as_str()
        ),
        (
            wire_payload.ciphertext_sha256.as_str(),
            wire_payload.plaintext_sha256.as_str()
        )
    );
}

#[test]
fn e2ee_media_meta_types_redact_secrets_in_debug_and_zeroize() {
    use zeroize::Zeroize as _;

    use super::{
        E2eeMediaCipherPayload, decode_staged_e2ee_media_keys, generate_staged_e2ee_media_keys,
    };

    let mut staged = generate_staged_e2ee_media_keys(true).expect("keys");
    let raw_key_b64 = staged.file_key_b64.clone();
    let dbg_staged = format!("{staged:?}");
    assert!(dbg_staged.contains("[REDACTED]"));
    assert!(!dbg_staged.contains(&raw_key_b64));

    let mut decoded = decode_staged_e2ee_media_keys(&staged).expect("dec");
    let dbg_decoded = format!("{decoded:?}");
    assert!(dbg_decoded.contains("[REDACTED]"));
    decoded.zeroize();
    assert_eq!(decoded.file_key, [0; 32]);
    assert_eq!(decoded.nonce_prefix, [0; 8]);

    let mut payload = E2eeMediaCipherPayload {
        v: E2EE_MEDIA_PAYLOAD_VERSION,
        caption: "super-secret-caption".to_owned(),
        file_name: "doc.pdf".to_owned(),
        mime_type: "application/pdf".to_owned(),
        plaintext_size_bytes: 42,
        width: None,
        height: None,
        has_thumbnail: false,
        file_key_b64: raw_key_b64.clone(),
        nonce_prefix_b64: staged.nonce_prefix_b64.clone(),
        plaintext_sha256: "a".repeat(64),
        ciphertext_sha256: "b".repeat(64),
        thumb_key_b64: None,
        thumb_nonce_prefix_b64: None,
        thumb_plaintext_sha256: None,
        thumb_ciphertext_sha256: None,
    };
    let dbg_payload = format!("{payload:?}");
    assert!(dbg_payload.contains("[REDACTED]"));
    assert!(!dbg_payload.contains("super-secret-caption"));
    assert!(!dbg_payload.contains(&raw_key_b64));
    payload.zeroize();
    assert!(payload.caption.is_empty());
    assert!(payload.file_key_b64.is_empty());
    staged.zeroize();
    assert!(staged.file_key_b64.is_empty());
}

#[tokio::test]
async fn cancelled_upload_invalid_input_when_outbox_absent_returns_cancelled() {
    let dir = tempdir().expect("tempdir");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (storage, media_svc, dispatcher, _bridge) = setup_e2ee_outbox_env(addr, dir.path()).await;
    stage_and_enqueue_e2ee_pdf(dir.path(), &media_svc, &dispatcher).await;

    let item = storage
        .reader()
        .get_ready_outbox_items(20_000, 10)
        .await
        .expect("q")
        .pop()
        .expect("item");
    let payload = super::super::domain::decode_outbox_payload(&item).expect("decode");

    // Simulate concurrent cancel: remove staged file + delete outbox row before upload opens file
    if let Some(ref p) = item.local_file_path {
        let _ = tokio::fs::remove_file(p).await;
    }
    let _ = storage
        .writer()
        .delete_outbox_item(&item.client_msg_id)
        .await
        .expect("del outbox");

    let res = dispatcher
        .prepare_staged_media_for_ws(&item, payload, 20_000)
        .await
        .expect("cancelled upload InvalidInput must not error");
    assert!(matches!(
        res,
        super::super::media_upload_worker::PreparedMediaDispatch::Cancelled
    ));
}
