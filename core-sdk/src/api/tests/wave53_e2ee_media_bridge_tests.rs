//! Wave 5.3 `M3` tests for `CoreE2eeSyncBridge`: `is_e2ee_enabled`, own-device E2EE media echo
//! reconstruction (with & without caption), and empty `body_text` echo without false desync.

use std::sync::{Arc, RwLock};

use chat_proto::v1 as proto;
use tempfile::{TempDir, tempdir};

use crate::api::dto::ClientPlatform;
use crate::api::phase4_e2ee_bridge::CoreE2eeSyncBridge;
use crate::api::phase4_state::Phase4RuntimeState;
use crate::secrets::{KeyringSecretStore, SecretStore};
use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    NewMessageRecord,
};
use crate::sync::outbox::e2ee_media_meta::{
    E2EE_MEDIA_PAYLOAD_VERSION, E2eeMediaCipherPayload, build_bound_e2ee_media_metadata,
    parse_e2ee_media_cipher_payload,
};
use crate::sync::{InboundDecryptResult, InboundE2eeDecryptor, OutboxE2eeEncryptor};
use crate::transport::{HttpClient, HttpClientConfig};

use super::fixtures::sample_config;

fn sample_e2ee_media_payload(caption: &str) -> E2eeMediaCipherPayload {
    E2eeMediaCipherPayload {
        v: E2EE_MEDIA_PAYLOAD_VERSION,
        caption: caption.to_owned(),
        file_name: "beach.jpg".to_owned(),
        mime_type: "image/jpeg".to_owned(),
        plaintext_size_bytes: 12_345,
        width: Some(800),
        height: Some(600),
        has_thumbnail: true,
        file_key_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_owned(),
        nonce_prefix_b64: "AAAAAAAAAAA=".to_owned(),
        plaintext_sha256: "a".repeat(64),
        ciphertext_sha256: "b".repeat(64),
        thumb_key_b64: Some("BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=".to_owned()),
        thumb_nonce_prefix_b64: Some("BBBBBBBBBBB=".to_owned()),
        thumb_plaintext_sha256: Some("c".repeat(64)),
        thumb_ciphertext_sha256: Some("d".repeat(64)),
    }
}

async fn setup_bridge_env() -> (TempDir, LocalStorage, CoreE2eeSyncBridge) {
    let dir = tempdir().expect("tempdir");
    let storage = DbConnectionFactory::new(DbConfig::new(
        dir.path().join("bridge_echo.db"),
        DeviceMemoryProfile::Desktop,
    ))
    .open_storage()
    .expect("storage");
    storage
        .writer()
        .upsert_conversation(ConversationRow {
            id: "conv-echo".to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("Echo".to_owned()),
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

    let phase4 = Arc::new(Phase4RuntimeState::new(&sample_config(
        &dir,
        ClientPlatform::Windows,
    )));
    let _ = phase4.update_conv_e2ee("conv-echo", |e| e.e2ee_enabled = true);
    let secrets: Arc<dyn SecretStore> =
        Arc::new(KeyringSecretStore::new_volatile_fallback("bridge-echo-m3"));
    let http = HttpClient::new(
        &HttpClientConfig::new("http://127.0.0.1:1".to_owned()),
        Arc::clone(&secrets),
    )
    .expect("http");
    http.set_session_credentials(None, Some("dev-self".to_owned()));
    let uid = Arc::new(RwLock::new(Some("u-self".to_owned())));
    let bridge = CoreE2eeSyncBridge::new(phase4, http, storage.clone(), secrets, uid);
    (dir, storage, bridge)
}

async fn insert_local_echo_row(
    storage: &LocalStorage,
    cli_id: &str,
    msg_type: &str,
    body_text: Option<&str>,
    media_id: Option<&str>,
    metadata_json: String,
) {
    storage
        .writer()
        .insert_message(NewMessageRecord {
            server_msg_id: None,
            client_msg_id: cli_id.to_owned(),
            conversation_id: "conv-echo".to_owned(),
            timeline_epoch: 1,
            seq_id: None,
            seq_sub_order: 0,
            sender_id: "u-self".to_owned(),
            msg_type: msg_type.to_owned(),
            body_text: body_text.map(ToOwned::to_owned),
            media_id: media_id.map(ToOwned::to_owned),
            reply_to_msg_id: None,
            metadata_json,
            send_status: "SENT".to_owned(),
            edited_at_ms: None,
            revoked_at_ms: None,
            created_at_ms: 10_000,
        })
        .await
        .expect("insert");
}

#[tokio::test]
async fn e2ee_bridge_reconstructs_own_media_echo() {
    let (_dir, storage, bridge) = setup_bridge_env().await;
    assert!(bridge.is_e2ee_enabled("conv-echo").await);
    assert!(!bridge.is_e2ee_enabled("conv-plain").await);

    let payload = sample_e2ee_media_payload("Biển đẹp");
    let wire_ct = bridge
        .encrypt_for_wire("conv-echo", &serde_json::to_string(&payload).expect("json"))
        .await
        .expect("enc")
        .expect("ct");
    let meta = build_bound_e2ee_media_metadata(None, Some("m-echo-1"), &payload);
    insert_local_echo_row(
        &storage,
        "cli-media-echo",
        "MEDIA",
        Some("Biển đẹp"),
        Some("m-echo-1"),
        meta,
    )
    .await;

    let echo_item = proto::MessageItem {
        server_msg_id: "srv-echo-1".to_owned(),
        client_msg_id: "cli-media-echo".to_owned(),
        conversation_id: "conv-echo".to_owned(),
        timeline_epoch: 1,
        seq_id: 1,
        sender_id: "u-self".to_owned(),
        msg_type: proto::MessageType::Media as i32,
        media: Some(proto::MediaMetadata {
            media_id: "m-echo-1".to_owned(),
            file_name: "encrypted.bin".to_owned(),
            mime_type: "application/octet-stream".to_owned(),
            size_bytes: 12_400,
            has_thumbnail: true,
            ..proto::MediaMetadata::default()
        }),
        e2ee_ciphertext: wire_ct,
        ..proto::MessageItem::default()
    };
    let res = bridge.decrypt_incoming(&echo_item).await;
    let InboundDecryptResult::Plaintext(restored_json) = res else {
        assert_eq!(res, InboundDecryptResult::Plaintext(String::new()));
        return;
    };
    let restored = parse_e2ee_media_cipher_payload(&restored_json).expect("valid payload");
    assert_eq!(
        (restored.caption.as_str(), restored.file_name.as_str()),
        ("Biển đẹp", "beach.jpg")
    );
    assert_eq!(restored.file_key_b64, payload.file_key_b64);
}

#[tokio::test]
async fn e2ee_bridge_handles_empty_body_own_echo_without_false_desync() {
    let (_dir, storage, bridge) = setup_bridge_env().await;
    let empty_ct = bridge
        .encrypt_for_wire("conv-echo", "")
        .await
        .expect("enc")
        .expect("ct");
    insert_local_echo_row(
        &storage,
        "cli-empty-echo",
        "TEXT",
        None,
        None,
        r#"{"e2ee":true}"#.to_owned(),
    )
    .await;
    let empty_echo = proto::MessageItem {
        server_msg_id: "srv-echo-2".to_owned(),
        client_msg_id: "cli-empty-echo".to_owned(),
        conversation_id: "conv-echo".to_owned(),
        timeline_epoch: 1,
        seq_id: 2,
        sender_id: "u-self".to_owned(),
        msg_type: proto::MessageType::Text as i32,
        e2ee_ciphertext: empty_ct,
        ..proto::MessageItem::default()
    };
    assert_eq!(
        bridge.decrypt_incoming(&empty_echo).await,
        InboundDecryptResult::Plaintext(String::new())
    );
}
