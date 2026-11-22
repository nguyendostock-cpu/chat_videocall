//! Unit tests for the Single-Writer `SQLite` OS thread, batch config, and markers.

use tempfile::tempdir;

use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, NewMessageRecord,
};

use super::{
    DEFAULT_INCREMENTAL_VACUUM_PAGES, MAX_BATCH_CHUNK_SIZE, MIN_BATCH_CHUNK_SIZE, WriteBatchConfig,
};

fn sample_conv(id: &str) -> ConversationRow {
    ConversationRow {
        id: id.to_owned(),
        conv_type: "DIRECT".to_owned(),
        title: Some("Writer Test".to_owned()),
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

fn sample_epoch_marker(conv_id: &str) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: None,
        client_msg_id: "marker-1".to_owned(),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: 2,
        seq_id: Some(0),
        seq_sub_order: 1,
        sender_id: "system".to_owned(),
        msg_type: "SYSTEM_EPOCH_RESET".to_owned(),
        body_text: None,
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        send_status: "SENT".to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms: 2_000,
    }
}

#[test]
fn write_batch_config_clamps_chunk_size_within_bounds() {
    // Arrange
    let too_small = WriteBatchConfig {
        batch_chunk_size: 0,
        ..WriteBatchConfig::default()
    };
    let too_large = WriteBatchConfig {
        batch_chunk_size: 5_000,
        ..WriteBatchConfig::default()
    };

    // Act & Assert
    assert_eq!(too_small.normalized_chunk_size(), MIN_BATCH_CHUNK_SIZE);
    assert_eq!(too_large.normalized_chunk_size(), MAX_BATCH_CHUNK_SIZE);
}

#[tokio::test]
async fn writer_enforces_marker_invariants_and_runs_checkpoint_maintenance() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("writer_unit.db");
    let storage = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop))
        .open_storage()
        .expect("open storage");
    storage
        .writer()
        .upsert_conversation(sample_conv("c1"))
        .await
        .expect("upsert conversation");
    let marker = sample_epoch_marker("c1");

    // Act
    let first = storage
        .writer()
        .insert_timeline_marker(marker.clone())
        .await
        .expect("insert marker");
    let duplicate = storage
        .writer()
        .insert_timeline_marker(marker)
        .await
        .expect("duplicate marker ignored");
    let cp = storage
        .writer()
        .checkpoint_passive()
        .await
        .expect("passive checkpoint");
    let maint = storage
        .writer()
        .run_idle_maintenance(0)
        .await
        .expect("idle maintenance");
    storage.writer().shutdown().await.expect("shutdown");

    // Assert
    assert!(first);
    assert!(!duplicate);
    assert!(cp.busy >= 0);
    assert_eq!(
        maint.vacuum_pages_requested,
        DEFAULT_INCREMENTAL_VACUUM_PAGES
    );
}
