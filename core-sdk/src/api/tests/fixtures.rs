//! Shared runtime lock, configuration factory, and Vietnamese chat seeder for `api::tests`.

use std::sync::OnceLock;

use chrono::Utc;
use tempfile::TempDir;
use tokio::sync::Mutex;

use crate::storage::{ConversationRow, NewMessageRecord};

use super::super::dto::{ClientPlatform, CoreInitConfig};
use super::super::runtime::get_runtime;

pub(in super::super) fn runtime_test_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

pub(super) fn sample_config(dir: &TempDir, platform: ClientPlatform) -> CoreInitConfig {
    CoreInitConfig {
        db_dir_path: dir.path().join("db").to_string_lossy().into_owned(),
        media_cache_dir_path: dir.path().join("media").to_string_lossy().into_owned(),
        server_base_url: "http://127.0.0.1:9".to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        platform,
        app_version: "0.1.0".to_owned(),
        device_name: "test-device".to_owned(),
        mobile_db_key_hex: Some("a".repeat(64)),
    }
}

pub(super) async fn seed_vietnamese_conversation(conv_id: &str) {
    let now_ms = Utc::now().timestamp_millis();
    let rt = get_runtime().expect("runtime active");
    rt.storage()
        .writer()
        .upsert_conversation(ConversationRow {
            id: conv_id.to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("Đồng bộ dự án".to_owned()),
            avatar_media_id: None,
            my_role: "OWNER".to_owned(),
            current_epoch: 1,
            server_head_seq: 1,
            last_read_seq_id: 0,
            unread_count: 1,
            muted_until_ms: None,
            last_message_preview: Some("hello".to_owned()),
            last_message_at_ms: Some(now_ms),
            updated_at_ms: now_ms,
        })
        .await
        .expect("seed conversation");
    let _ = rt
        .storage()
        .writer()
        .insert_message(NewMessageRecord {
            server_msg_id: Some("srv-1".to_owned()),
            client_msg_id: "cli-1".to_owned(),
            conversation_id: conv_id.to_owned(),
            timeline_epoch: 1,
            seq_id: Some(1),
            seq_sub_order: 0,
            sender_id: "user-1".to_owned(),
            msg_type: "TEXT".to_owned(),
            body_text: Some("ĐỒNG BỘ dữ liệu tiếng Việt không dấu".to_owned()),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: "{}".to_owned(),
            send_status: "SENT".to_owned(),
            edited_at_ms: None,
            revoked_at_ms: None,
            created_at_ms: now_ms - 1000,
        })
        .await
        .expect("seed message");
}
