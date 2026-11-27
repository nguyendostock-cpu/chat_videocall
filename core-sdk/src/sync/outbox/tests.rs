//! Unit tests for Outbox Functional Core (`domain.rs`) and per-room FIFO `OutboxDispatcher`.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use tempfile::tempdir;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    NewMessageRecord, PageDirection,
};
use crate::transport::{BackoffConfig, CoreErrorCode, SdkEvent, TransportError, WsTransport};

use super::domain::{
    compute_next_retry_at_ms, is_permanent_outbox_error, map_permanent_message_status,
};
use super::{
    OUTBOX_STATUS_FAILED_PERMANENT, OutboundMediaMeta, OutboxDispatcher,
    SEND_STATUS_FAILED_NO_PERMISSION, SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE, SEND_STATUS_SENT,
};

#[derive(Debug, Default)]
struct MockOutboxTransport {
    sent_client_ids: Mutex<Vec<String>>,
    edit_requests: Mutex<Vec<proto::EditMessageRequest>>,
    revoke_requests: Mutex<Vec<proto::RevokeMessageRequest>>,
    fail_for_body: Mutex<Vec<(String, CoreErrorCode)>>,
    next_seq: Mutex<u64>,
}

impl MockOutboxTransport {
    fn set_failure_for_body(&self, body: &str, code: CoreErrorCode) {
        self.fail_for_body
            .lock()
            .expect("lock")
            .push((body.to_owned(), code));
    }

    fn handle_send_msg(
        &self,
        req: proto::SendMessageRequest,
    ) -> Result<proto::WirePayload, TransportError> {
        self.sent_client_ids
            .lock()
            .expect("lock")
            .push(req.client_msg_id.clone());
        let fail = self
            .fail_for_body
            .lock()
            .expect("lock")
            .iter()
            .find(|(b, _)| b == &req.body_text)
            .map(|(_, c)| *c);
        if let Some(code) = fail {
            return Err(TransportError::new(code, "simulated failure"));
        }
        let seq = {
            let mut guard = self.next_seq.lock().expect("lock");
            *guard += 1;
            *guard
        };
        Ok(proto::WirePayload {
            body: Some(wire_payload::Body::SendMessageAck(proto::SendMessageAck {
                conversation_id: req.conversation_id,
                client_msg_id: req.client_msg_id,
                server_msg_id: format!("srv-{seq}"),
                timeline_epoch: 1,
                seq_id: seq,
                created_at_ms: 5_000,
                is_duplicate: false,
            })),
        })
    }
}

#[async_trait]
impl WsTransport for MockOutboxTransport {
    async fn send_request(
        &self,
        payload: proto::WirePayload,
    ) -> Result<proto::WirePayload, TransportError> {
        match payload.body {
            Some(wire_payload::Body::SendMessageRequest(req)) => self.handle_send_msg(req),
            Some(wire_payload::Body::EditMessageRequest(req)) => {
                let (conv, msg_id) = (req.conversation_id.clone(), req.server_msg_id.clone());
                self.edit_requests.lock().expect("lock").push(req);
                Ok(proto::WirePayload {
                    body: Some(wire_payload::Body::EditMessageAck(proto::EditMessageAck {
                        conversation_id: conv,
                        server_msg_id: msg_id,
                        edited_at_ms: 9_000,
                    })),
                })
            }
            Some(wire_payload::Body::RevokeMessageRequest(req)) => {
                let (conv, msg_id) = (req.conversation_id.clone(), req.server_msg_id.clone());
                self.revoke_requests.lock().expect("lock").push(req);
                Ok(proto::WirePayload {
                    body: Some(wire_payload::Body::RevokeMessageAck(
                        proto::RevokeMessageAck {
                            conversation_id: conv,
                            server_msg_id: msg_id,
                            revoked_at_ms: 9_500,
                        },
                    )),
                })
            }
            _ => Err(TransportError::new(CoreErrorCode::Internal, "unexpected")),
        }
    }

    async fn send_fire_and_forget(
        &self,
        _payload: proto::WirePayload,
    ) -> Result<(), TransportError> {
        Ok(())
    }
}

async fn setup_storage() -> (tempfile::TempDir, LocalStorage) {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("outbox_test.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    let storage = factory.open_storage().expect("open storage");
    for cid in ["room-a", "room-b"] {
        storage
            .writer()
            .upsert_conversation(ConversationRow {
                id: cid.to_owned(),
                conv_type: "DIRECT".to_owned(),
                title: Some(cid.to_owned()),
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
    }
    (dir, storage)
}

async fn query_outbox_status(storage: &LocalStorage, client_msg_id: &str) -> String {
    let cid = client_msg_id.to_owned();
    storage
        .reader()
        .execute(move |conn| {
            let s: String = conn.query_row(
                "SELECT status FROM outbox_queue WHERE client_msg_id = ?1",
                rusqlite::params![cid],
                |r| r.get(0),
            )?;
            Ok(s)
        })
        .await
        .expect("query outbox status")
}

#[test]
fn outbox_domain_classifies_permanent_errors_and_computes_retry_backoff() {
    // Arrange & Act & Assert
    assert!(is_permanent_outbox_error(CoreErrorCode::Forbidden));
    assert!(is_permanent_outbox_error(CoreErrorCode::PayloadTooLarge));
    assert!(!is_permanent_outbox_error(CoreErrorCode::RateLimited));
    assert!(!is_permanent_outbox_error(
        CoreErrorCode::ServiceUnavailable
    ));
    assert_eq!(
        map_permanent_message_status(CoreErrorCode::PayloadTooLarge),
        SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        map_permanent_message_status(CoreErrorCode::Forbidden),
        SEND_STATUS_FAILED_NO_PERMISSION
    );
    assert_eq!(
        compute_next_retry_at_ms(BackoffConfig::default(), 0, None, 1_000),
        1_500
    );
    assert_eq!(
        compute_next_retry_at_ms(BackoffConfig::default(), 2, Some(7_000), 1_000),
        8_000
    );
}

async fn enqueue_isolation_scenario(
    dispatcher: &OutboxDispatcher,
) -> (String, String, String, String) {
    let m1 = dispatcher
        .enqueue_text_message("room-a", "u1", "forbidden-msg", None, 1_000)
        .await
        .expect("enqueue m1");
    let m2 = dispatcher
        .enqueue_text_message("room-a", "u1", "oversized-msg", None, 1_001)
        .await
        .expect("enqueue m2");
    let m3 = dispatcher
        .enqueue_text_message("room-a", "u1", "ok-after-permanent-in-room-a", None, 1_002)
        .await
        .expect("enqueue m3");
    let m4 = dispatcher
        .enqueue_text_message("room-b", "u1", "ok-in-room-b", None, 1_003)
        .await
        .expect("enqueue m4");
    assert_eq!(
        Uuid::parse_str(&m1.client_msg_id)
            .expect("uuid")
            .get_version_num(),
        7
    );
    (
        m1.client_msg_id,
        m2.client_msg_id,
        m3.client_msg_id,
        m4.client_msg_id,
    )
}

async fn assert_isolation_persisted_state(
    storage: &LocalStorage,
    id1: &str,
    id2: &str,
    id3: &str,
    id4: &str,
) {
    let pending_a = storage
        .reader()
        .get_pending_messages("room-a")
        .await
        .expect("pending a");
    let committed_a = storage
        .reader()
        .get_messages_page("room-a", None, PageDirection::Older, 10)
        .await
        .expect("committed a");
    let committed_b = storage
        .reader()
        .get_messages_page("room-b", None, PageDirection::Older, 10)
        .await
        .expect("committed b");
    let ready_after = storage
        .reader()
        .get_ready_outbox_items(9_999, 20)
        .await
        .expect("ready");

    assert!(ready_after.is_empty());
    assert_eq!(pending_a.len(), 2);
    assert_eq!(
        (
            pending_a[0].client_msg_id.as_str(),
            pending_a[0].send_status.as_str()
        ),
        (id1, SEND_STATUS_FAILED_NO_PERMISSION)
    );
    assert_eq!(
        (
            pending_a[1].client_msg_id.as_str(),
            pending_a[1].send_status.as_str()
        ),
        (id2, SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE)
    );
    assert_eq!(
        (
            committed_a.len(),
            committed_a[0].client_msg_id.as_str(),
            committed_a[0].send_status.as_str()
        ),
        (1, id3, SEND_STATUS_SENT)
    );
    assert_eq!(
        (
            committed_b.len(),
            committed_b[0].client_msg_id.as_str(),
            committed_b[0].send_status.as_str()
        ),
        (1, id4, SEND_STATUS_SENT)
    );
    assert_eq!(
        query_outbox_status(storage, id1).await,
        OUTBOX_STATUS_FAILED_PERMANENT
    );
}

#[tokio::test]
async fn outbox_isolates_403_and_413_permanent_errors_without_blocking_same_or_other_rooms() {
    // Arrange
    let (_dir, storage) = setup_storage().await;
    let (ev_tx, _ev_rx) = mpsc::channel(32);
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), Some(ev_tx));
    let transport = Arc::new(MockOutboxTransport::default());
    transport.set_failure_for_body("forbidden-msg", CoreErrorCode::Forbidden);
    transport.set_failure_for_body("oversized-msg", CoreErrorCode::PayloadTooLarge);
    let (id1, id2, id3, id4) = enqueue_isolation_scenario(&dispatcher).await;

    // Act
    let report = dispatcher
        .drain_ready(transport.as_ref(), 2_000, 20)
        .await
        .expect("drain");

    // Assert
    assert_eq!(
        (
            report.permanent_failed_count,
            report.sent_count,
            report.paused_rooms_count
        ),
        (2, 2, 0)
    );
    assert_isolation_persisted_state(&storage, &id1, &id2, &id3, &id4).await;
}

fn seed_sent_text_record(
    conv_id: &str,
    srv_id: &str,
    cli_id: &str,
    epoch: i64,
    seq: i64,
    body: &str,
    created_at_ms: i64,
) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: Some(srv_id.to_owned()),
        client_msg_id: cli_id.to_owned(),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: epoch,
        seq_id: Some(seq),
        seq_sub_order: 0,
        sender_id: "u1".to_owned(),
        msg_type: "TEXT".to_owned(),
        body_text: Some(body.to_owned()),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        send_status: SEND_STATUS_SENT.to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms,
    }
}

fn assert_partition_key_requests(transport: &MockOutboxTransport) {
    let edits = transport.edit_requests.lock().expect("lock");
    assert_eq!(edits.len(), 1);
    assert_eq!(
        (
            edits[0].timeline_epoch,
            edits[0].seq_id,
            edits[0].original_created_at_ms
        ),
        (3, 77, 1_700_000_123_456)
    );
    let revokes = transport.revoke_requests.lock().expect("lock");
    assert_eq!(revokes.len(), 1);
    assert_eq!(
        (
            revokes[0].timeline_epoch,
            revokes[0].seq_id,
            revokes[0].original_created_at_ms
        ),
        (3, 77, 1_700_000_123_456)
    );
}

#[tokio::test]
async fn outbox_edit_and_revoke_read_partition_key_fields_from_sqlite() {
    let (_dir, storage) = setup_storage().await;
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), None);
    let transport = Arc::new(MockOutboxTransport::default());

    let msg = seed_sent_text_record(
        "room-a",
        "srv-42",
        "cli-42",
        3,
        77,
        "bản gốc",
        1_700_000_123_456,
    );
    let _ = storage
        .writer()
        .insert_message(msg)
        .await
        .expect("seed msg");
    let _ = dispatcher
        .enqueue_edit_message("room-a", "srv-42", "đã chỉnh sửa", 2_000)
        .await
        .expect("edit");
    let _ = dispatcher
        .enqueue_revoke_message("room-a", "srv-42", 2_001)
        .await
        .expect("revoke");
    let report = dispatcher
        .drain_ready(transport.as_ref(), 3_000, 10)
        .await
        .expect("drain");

    assert_eq!(report.sent_count, 2);
    assert_partition_key_requests(&transport);
    let conv = storage
        .reader()
        .get_conversation("room-a")
        .await
        .expect("conv")
        .expect("present");
    assert_eq!(
        conv.last_message_preview.as_deref(),
        Some("\u{001F}p1|revoked")
    );
}

#[tokio::test]
async fn outbox_media_meta_updates_preview_at_0ms() {
    let (_dir, storage) = setup_storage().await;
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), None);

    let enq = dispatcher
        .enqueue_media_message(
            "room-a",
            "u1",
            OutboundMediaMeta {
                media_id: "media-99".to_owned(),
                file_name: "sunset.jpg".to_owned(),
                mime_type: "image/jpeg".to_owned(),
                size_bytes: 2048,
                width: 800,
                height: 600,
                has_thumbnail: true,
                local_file_path: Some("/tmp/sunset.jpg".to_owned()),
            },
            Some("Hoàng hôn".to_owned()),
            None,
            4_000,
        )
        .await
        .expect("enqueue media");

    let conv = storage
        .reader()
        .get_conversation("room-a")
        .await
        .expect("conv")
        .expect("present");
    let msg = storage
        .reader()
        .get_message_by_client_id("room-a", &enq.client_msg_id)
        .await
        .expect("msg")
        .expect("present");
    assert_eq!(
        conv.last_message_preview.as_deref(),
        Some("\u{001F}p1|media|image|Hoàng hôn")
    );
    assert!(msg.metadata_json.contains("\"mime_type\":\"image/jpeg\""));
}

#[tokio::test]
async fn outbox_edit_ack_refreshes_preview_and_emits_conversation_upserted() {
    let (_dir, storage) = setup_storage().await;
    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), Some(ev_tx));
    let transport = Arc::new(MockOutboxTransport::default());

    let _ = storage
        .writer()
        .insert_message(seed_sent_text_record(
            "room-b",
            "srv-edit-ack",
            "cli-edit-ack",
            1,
            5,
            "before edit",
            5_000,
        ))
        .await
        .expect("seed");
    let _ = dispatcher
        .enqueue_edit_message("room-b", "srv-edit-ack", "after edit ack", 6_000)
        .await
        .expect("enqueue edit");
    let _ = dispatcher
        .drain_ready(transport.as_ref(), 6_500, 10)
        .await
        .expect("drain");

    let conv_b = storage
        .reader()
        .get_conversation("room-b")
        .await
        .expect("conv b")
        .expect("present");
    assert_eq!(
        conv_b.last_message_preview.as_deref(),
        Some("after edit ack")
    );
    let mut saw_room_b_upsert = false;
    while let Ok(ev) = ev_rx.try_recv() {
        if matches!(
            ev,
            SdkEvent::ConversationUpserted { ref conversation_id } if conversation_id == "room-b"
        ) {
            saw_room_b_upsert = true;
        }
    }
    assert!(saw_room_b_upsert);
}

async fn spawn_mock_staged_upload_server(
    listener: tokio::net::TcpListener,
    addr: std::net::SocketAddr,
    presign_hits: Arc<std::sync::atomic::AtomicUsize>,
) {
    use std::sync::atomic::Ordering;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    for _ in 0..3_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let mut buf = vec![0_u8; 4096];
        let n = sock.read(&mut buf).await.expect("read");
        let head = String::from_utf8_lossy(&buf[..n]).into_owned();
        if head.starts_with("POST /api/v1/media/presign-upload ") {
            presign_hits.fetch_add(1, Ordering::SeqCst);
            assert!(
                head.to_ascii_lowercase()
                    .contains("idempotency-key: cli-offline-media-1")
            );
            let body = format!(
                r#"{{"media_id":"srv-media-77","storage_backend":"LOCAL_FS","upload_method":"PUT","upload_url":"http://{addr}/api/v1/media/srv-media-77/stream","required_headers":{{}},"expires_at":"2026-12-01T00:00:00Z"}}"#
            );
            let resp = format!(
                "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.expect("presign");
        } else if head.starts_with("PUT /api/v1/media/srv-media-77/stream ") {
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .expect("put");
        } else if head.starts_with("POST /api/v1/media/srv-media-77/complete ") {
            let body = r#"{"media_id":"srv-media-77","detected_mime":"application/pdf","actual_size_bytes":30,"status":"READY"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.expect("complete");
        }
    }
}

async fn stage_and_enqueue_test_pdf(
    dir: &std::path::Path,
    media_svc: &crate::media::MediaTransferService,
    dispatcher: &OutboxDispatcher,
) {
    use super::StagedOutboundMedia;
    use crate::media::StageOutboundMediaParams;

    let src_pdf = dir.join("contract.pdf");
    tokio::fs::write(&src_pdf, b"%PDF-1.7 offline-media-payload")
        .await
        .expect("pdf");
    let staged = media_svc
        .stage_outbound_media(StageOutboundMediaParams {
            client_msg_id: "cli-offline-media-1".to_owned(),
            conversation_id: "room-a".to_owned(),
            local_file_path: src_pdf,
            preserve_original_quality: false,
            now_ms: 10_000,
        })
        .await
        .expect("stage");
    let _ = dispatcher
        .enqueue_staged_media_message(
            "room-a",
            "u1",
            StagedOutboundMedia {
                client_msg_id: "cli-offline-media-1".to_owned(),
                file_name: staged.file_name,
                mime_type: staged.mime_type,
                size_bytes: staged.size_bytes,
                width: 0,
                height: 0,
                has_thumbnail: false,
                staged_file_path: staged.staged_path.to_string_lossy().into_owned(),
            },
            Some("retry-once".to_owned()),
            None,
            10_000,
        )
        .await
        .expect("enqueue staged");
}

#[tokio::test]
async fn outbox_staged_media_uploads_once_binds_media_id_and_retries_ws_without_reupload() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    use crate::media::MediaTransferService;
    use crate::secrets::{KeyringSecretStore, SecretString};
    use crate::transport::{HttpClient, HttpClientConfig};

    let (dir, storage) = setup_storage().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let presign_hits = Arc::new(AtomicUsize::new(0));
    let srv = tokio::spawn(spawn_mock_staged_upload_server(
        listener,
        addr,
        Arc::clone(&presign_hits),
    ));

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback(
        "outbox-media-test",
    ));
    let http =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    http.set_session_credentials(Some(SecretString::new("jwt-o")), Some("dev-o".to_owned()));
    let media_svc =
        MediaTransferService::new(http, storage.clone(), dir.path().join("cache"), None)
            .expect("ms");
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), None)
        .with_media_service(media_svc.clone());
    stage_and_enqueue_test_pdf(dir.path(), &media_svc, &dispatcher).await;

    let transport = Arc::new(MockOutboxTransport::default());
    transport.set_failure_for_body("retry-once", CoreErrorCode::ServiceUnavailable);
    let r1 = dispatcher
        .drain_ready(transport.as_ref(), 10_500, 10)
        .await
        .expect("drain 1");
    srv.await.expect("srv");
    assert_eq!(
        (
            r1.sent_count,
            r1.retry_scheduled_count,
            presign_hits.load(Ordering::SeqCst)
        ),
        (0, 1, 1)
    );

    transport.fail_for_body.lock().expect("lock").clear();
    let r2 = dispatcher
        .drain_ready(transport.as_ref(), 20_000, 10)
        .await
        .expect("drain 2");
    assert_eq!((r2.sent_count, presign_hits.load(Ordering::SeqCst)), (1, 1));
    let msg = storage
        .reader()
        .get_message_by_client_id("room-a", "cli-offline-media-1")
        .await
        .expect("q")
        .expect("msg");
    assert_eq!(
        (msg.media_id.as_deref(), msg.send_status.as_str()),
        (Some("srv-media-77"), SEND_STATUS_SENT)
    );
}

async fn read_mock_http_req(sock: &mut tokio::net::TcpStream) -> String {
    use tokio::io::AsyncReadExt as _;
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0_u8; 4096];
    let mut body_start = None;
    let mut content_len = 0_usize;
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
    String::from_utf8_lossy(&buf[..body_start.unwrap_or(buf.len())]).into_owned()
}

fn make_test_media_svc(
    addr: std::net::SocketAddr,
    name: &str,
    storage: LocalStorage,
    cache_dir: std::path::PathBuf,
) -> crate::media::MediaTransferService {
    use crate::media::MediaTransferService;
    use crate::secrets::{KeyringSecretStore, SecretString};
    use crate::transport::{HttpClient, HttpClientConfig};

    let secrets = Arc::new(KeyringSecretStore::new_volatile_fallback(name));
    let http =
        HttpClient::new(&HttpClientConfig::new(format!("http://{addr}")), secrets).expect("http");
    http.set_session_credentials(Some(SecretString::new("jwt-t")), Some("dev-t".to_owned()));
    MediaTransferService::new(http, storage, cache_dir, None).expect("ms")
}

async fn write_http_resp(sock: &mut tokio::net::TcpStream, status: &str, body: &str) {
    use tokio::io::AsyncWriteExt as _;
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    sock.write_all(resp.as_bytes()).await.expect("write resp");
}

async fn serve_batch_five_uploads(
    listener: tokio::net::TcpListener,
    addr: std::net::SocketAddr,
    presign_hits: Arc<std::sync::atomic::AtomicUsize>,
) {
    use std::sync::atomic::Ordering;
    let mut next_id = 0_usize;
    for _ in 0..15_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let head = read_mock_http_req(&mut sock).await;
        if head.starts_with("POST /api/v1/media/presign-upload ") {
            next_id += 1;
            presign_hits.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            let mid = format!("srv-batch-{next_id}");
            let body = format!(
                r#"{{"media_id":"{mid}","storage_backend":"LOCAL_FS","upload_method":"PUT","upload_url":"http://{addr}/api/v1/media/{mid}/stream","required_headers":{{}},"expires_at":"2026-12-01T00:00:00Z"}}"#
            );
            write_http_resp(&mut sock, "201 Created", &body).await;
        } else if head.starts_with("PUT /api/v1/media/") {
            write_http_resp(&mut sock, "200 OK", "").await;
        } else if head.starts_with("POST /api/v1/media/") {
            let mid = head
                .split_whitespace()
                .nth(1)
                .and_then(|p| p.strip_prefix("/api/v1/media/"))
                .and_then(|p| p.strip_suffix("/complete"))
                .expect("mid");
            let body = format!(
                r#"{{"media_id":"{mid}","detected_mime":"application/pdf","actual_size_bytes":16,"status":"READY"}}"#
            );
            write_http_resp(&mut sock, "200 OK", &body).await;
        }
    }
}

async fn stage_and_enqueue_pdf_item(
    dir: &std::path::Path,
    media_svc: &crate::media::MediaTransferService,
    dispatcher: &OutboxDispatcher,
    cid: &str,
    payload: &[u8],
    now_ms: i64,
) -> crate::media::StagedMediaArtifact {
    use super::StagedOutboundMedia;
    use crate::media::StageOutboundMediaParams;

    let src = dir.join(format!("{cid}.pdf"));
    tokio::fs::write(&src, payload).await.expect("pdf");
    let staged = media_svc
        .stage_outbound_media(StageOutboundMediaParams {
            client_msg_id: cid.to_owned(),
            conversation_id: "room-a".to_owned(),
            local_file_path: src,
            preserve_original_quality: false,
            now_ms,
        })
        .await
        .expect("stage");
    let _ = dispatcher
        .enqueue_staged_media_message(
            "room-a",
            "u1",
            StagedOutboundMedia {
                client_msg_id: cid.to_owned(),
                file_name: staged.file_name.clone(),
                mime_type: staged.mime_type.clone(),
                size_bytes: staged.size_bytes,
                width: 0,
                height: 0,
                has_thumbnail: false,
                staged_file_path: staged.staged_path.to_string_lossy().into_owned(),
            },
            None,
            None,
            now_ms,
        )
        .await
        .expect("enqueue");
    staged
}

async fn assert_monotonic_send_status(storage: &LocalStorage, msg: &crate::storage::MessageRow) {
    let mut stale = seed_sent_text_record(
        "room-a",
        msg.server_msg_id.as_deref().unwrap_or("srv"),
        &msg.client_msg_id,
        msg.timeline_epoch,
        msg.seq_id.expect("seq"),
        "",
        msg.created_at_ms,
    );
    stale.send_status = SEND_STATUS_FAILED_NO_PERMISSION.to_owned();
    let _ = storage
        .writer()
        .upsert_messages_batch(vec![stale])
        .await
        .expect("upsert stale");
    let reloaded = storage
        .reader()
        .get_message_by_client_id("room-a", &msg.client_msg_id)
        .await
        .expect("reload")
        .expect("present");
    assert_eq!(reloaded.send_status, SEND_STATUS_SENT);
}

#[tokio::test]
async fn concurrent_five_item_drain_uploads_once_with_zero_failures_and_monotonic_send_status() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    let (dir, storage) = setup_storage().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let presign_hits = Arc::new(AtomicUsize::new(0));
    let srv = tokio::spawn(serve_batch_five_uploads(
        listener,
        addr,
        Arc::clone(&presign_hits),
    ));

    let media_svc = make_test_media_svc(addr, "batch-5", storage.clone(), dir.path().join("cache"));
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), None)
        .with_media_service(media_svc.clone());
    for i in 1..=5_i64 {
        let _ = stage_and_enqueue_pdf_item(
            dir.path(),
            &media_svc,
            &dispatcher,
            &format!("cli-batch-{i}"),
            format!("%PDF-1.7 item-{i:02}").as_bytes(),
            10_000 + i,
        )
        .await;
    }

    let transport = Arc::new(MockOutboxTransport::default());
    let mut handles = Vec::new();
    for _ in 0..5_usize {
        let (d, t) = (dispatcher.clone(), Arc::clone(&transport));
        handles.push(tokio::spawn(async move {
            d.drain_ready(t.as_ref(), 20_000, 20).await.expect("drain")
        }));
    }
    let (mut sent, mut perm) = (0_usize, 0_usize);
    for h in handles {
        let r = h.await.expect("join");
        sent += r.sent_count;
        perm += r.permanent_failed_count;
    }
    srv.await.expect("srv");
    assert_eq!((sent, perm, presign_hits.load(Ordering::SeqCst)), (5, 0, 5));

    let committed = storage
        .reader()
        .get_messages_page("room-a", None, PageDirection::Older, 10)
        .await
        .expect("page");
    assert_eq!(committed.len(), 5);
    assert!(committed.iter().all(|m| m.send_status == SEND_STATUS_SENT));
    assert_monotonic_send_status(&storage, &committed[0]).await;
}

async fn serve_crash_window_b_mock(listener: tokio::net::TcpListener, addr: std::net::SocketAddr) {
    let mut put_calls = 0_usize;
    for _ in 0..6_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let head = read_mock_http_req(&mut sock).await;
        if head.starts_with("POST /api/v1/media/presign-upload ") {
            let body = format!(
                r#"{{"media_id":"srv-crash-b","storage_backend":"LOCAL_FS","upload_method":"PUT","upload_url":"http://{addr}/api/v1/media/srv-crash-b/stream","required_headers":{{}},"expires_at":"2026-12-01T00:00:00Z"}}"#
            );
            write_http_resp(&mut sock, "200 OK", &body).await;
        } else if head.starts_with("PUT /api/v1/media/srv-crash-b/stream ") {
            put_calls += 1;
            let status = if put_calls == 1 {
                "200 OK"
            } else {
                "409 Conflict"
            };
            write_http_resp(&mut sock, status, "").await;
        } else if head.starts_with("POST /api/v1/media/srv-crash-b/complete ") {
            let body = r#"{"media_id":"srv-crash-b","detected_mime":"application/pdf","actual_size_bytes":22,"status":"READY"}"#;
            write_http_resp(&mut sock, "200 OK", body).await;
        }
    }
}

#[tokio::test]
async fn crash_window_b_preserves_staged_file_recovers_on_409_put_and_deletes_after_bind() {
    use crate::media::UploadStagedMediaParams;

    let (dir, storage) = setup_storage().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_crash_window_b_mock(listener, addr));

    let media_svc = make_test_media_svc(addr, "crash-b", storage.clone(), dir.path().join("cache"));
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), None)
        .with_media_service(media_svc.clone());
    let staged = stage_and_enqueue_pdf_item(
        dir.path(),
        &media_svc,
        &dispatcher,
        "cli-crash-b",
        b"%PDF-1.7 crash-windowb",
        10_000,
    )
    .await;

    let first_up = media_svc
        .upload_staged_media(UploadStagedMediaParams {
            client_msg_id: "cli-crash-b".to_owned(),
            conversation_id: "room-a".to_owned(),
            staged_file_path: staged.staged_path.clone(),
            file_name: staged.file_name.clone(),
            media_kind: "FILE".to_owned(),
            width: None,
            height: None,
            thumbnail_path: None,
            now_ms: 10_100,
        })
        .await
        .expect("run 1 upload");
    assert!(staged.staged_path.exists());

    let transport = Arc::new(MockOutboxTransport::default());
    let report = dispatcher
        .drain_ready(transport.as_ref(), 10_500, 10)
        .await
        .expect("restart drain");
    srv.await.expect("srv");

    assert_eq!((report.sent_count, report.permanent_failed_count), (1, 0));
    assert!(!staged.staged_path.exists());
    assert!(first_up.local_path.exists());
}

async fn serve_late_cancel_mock(
    listener: tokio::net::TcpListener,
    addr: std::net::SocketAddr,
    storage: LocalStorage,
) {
    for _ in 0..3_usize {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let head = read_mock_http_req(&mut sock).await;
        if head.starts_with("POST /api/v1/media/presign-upload ") {
            let body = format!(
                r#"{{"media_id":"srv-late-cancel","storage_backend":"LOCAL_FS","upload_method":"PUT","upload_url":"http://{addr}/api/v1/media/srv-late-cancel/stream","required_headers":{{}},"expires_at":"2026-12-01T00:00:00Z"}}"#
            );
            write_http_resp(&mut sock, "200 OK", &body).await;
        } else if head.starts_with("PUT /api/v1/media/srv-late-cancel/stream ") {
            write_http_resp(&mut sock, "200 OK", "").await;
        } else if head.starts_with("POST /api/v1/media/srv-late-cancel/complete ") {
            let _ = storage
                .writer()
                .cancel_pending_outbox_message(
                    "cli-late-cancel",
                    Some("u1".to_owned()),
                    Some("SEND_MEDIA".to_owned()),
                )
                .await
                .expect("cancel during complete");
            let body = r#"{"media_id":"srv-late-cancel","detected_mime":"application/pdf","actual_size_bytes":20,"status":"READY"}"#;
            write_http_resp(&mut sock, "200 OK", body).await;
        }
    }
}

#[tokio::test]
async fn late_cancel_during_complete_cleans_up_uploaded_files_and_media_cache_row() {
    let (dir, storage) = setup_storage().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(serve_late_cancel_mock(listener, addr, storage.clone()));

    let cache_dir = dir.path().join("cache");
    let media_svc = make_test_media_svc(addr, "late-cancel", storage.clone(), cache_dir.clone());
    let dispatcher = OutboxDispatcher::new(storage.clone(), BackoffConfig::default(), None)
        .with_media_service(media_svc.clone());
    let _ = stage_and_enqueue_pdf_item(
        dir.path(),
        &media_svc,
        &dispatcher,
        "cli-late-cancel",
        b"%PDF-1.7 late-cancel",
        10_000,
    )
    .await;

    let transport = Arc::new(MockOutboxTransport::default());
    let report = dispatcher
        .drain_ready(transport.as_ref(), 10_500, 10)
        .await
        .expect("drain");
    srv.await.expect("srv");

    assert_eq!((report.sent_count, report.permanent_failed_count), (0, 0));
    assert!(
        storage
            .reader()
            .get_media_cache_by_id("srv-late-cancel")
            .await
            .expect("q")
            .is_none()
    );
    let remaining: Vec<_> = std::fs::read_dir(&cache_dir).expect("dir").collect();
    assert!(remaining.is_empty());
}
