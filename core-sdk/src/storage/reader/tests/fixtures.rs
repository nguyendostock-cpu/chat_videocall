//! Shared `SQLite` storage builders and row factories for `reader/` unit tests.

use tempfile::tempdir;

use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    NewMessageRecord,
};

pub(super) fn sample_conversation(id: &str) -> ConversationRow {
    ConversationRow {
        id: id.to_owned(),
        conv_type: "DIRECT".to_owned(),
        title: Some("Phòng thử nghiệm".to_owned()),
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
    }
}

pub(super) fn sample_message(conv_id: &str, seq: i64, body: &str) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: Some(format!("srv-{conv_id}-{seq}")),
        client_msg_id: format!("cli-{conv_id}-{seq}"),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: 1,
        seq_id: Some(seq),
        seq_sub_order: 0,
        sender_id: "user-1".to_owned(),
        msg_type: "TEXT".to_owned(),
        body_text: Some(body.to_owned()),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        send_status: "SENT".to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms: 1_000 + seq,
    }
}

pub(super) fn open_test_storage(
    file_name: &str,
    profile: DeviceMemoryProfile,
    pool_size: usize,
) -> (tempfile::TempDir, LocalStorage) {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join(file_name);
    let factory =
        DbConnectionFactory::new(DbConfig::new(&db_path, profile).with_reader_pool_size(pool_size));
    let storage = factory.open_storage().expect("open local storage");
    (dir, storage)
}
