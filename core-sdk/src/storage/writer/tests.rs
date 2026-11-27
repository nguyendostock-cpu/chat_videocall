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

async fn seed_pending_media_for_writer_test(storage: &crate::storage::LocalStorage) {
    use crate::storage::{MediaCacheRow, NewOutboxItem};

    let mut conv = sample_conv("c-media");
    conv.last_message_preview = Some("\u{001F}p1|media|image|photo.jpg".to_owned());
    storage
        .writer()
        .upsert_conversation(conv)
        .await
        .expect("conv");
    let _ = storage
        .writer()
        .insert_message(NewMessageRecord {
            server_msg_id: None,
            client_msg_id: "cli-m1".to_owned(),
            conversation_id: "c-media".to_owned(),
            timeline_epoch: 2,
            seq_id: None,
            seq_sub_order: 0,
            sender_id: "u1".to_owned(),
            msg_type: "MEDIA".to_owned(),
            body_text: Some("cap".to_owned()),
            media_id: Some("cli-m1".to_owned()),
            reply_to_msg_id: None,
            metadata_json: r#"{"media":{"media_id":"cli-m1"}}"#.to_owned(),
            send_status: "SENDING".to_owned(),
            edited_at_ms: None,
            revoked_at_ms: None,
            created_at_ms: 2_000,
        })
        .await
        .expect("insert msg");
    let _ = storage
        .writer()
        .enqueue_outbox(NewOutboxItem {
            client_msg_id: "cli-m1".to_owned(),
            conversation_id: "c-media".to_owned(),
            payload_type: "SEND_MEDIA".to_owned(),
            payload_blob: vec![1, 2, 3],
            local_file_path: Some("/cache/staged.jpg".to_owned()),
            next_retry_at_ms: 2_000,
            created_at_ms: 2_000,
        })
        .await
        .expect("enqueue");
    storage
        .writer()
        .upsert_media_cache(MediaCacheRow {
            media_id: "cli-m1".to_owned(),
            conversation_id: Some("c-media".to_owned()),
            file_name: "staged.jpg".to_owned(),
            mime_type: "image/jpeg".to_owned(),
            size_bytes: 100,
            local_path: Some("/cache/staged.jpg".to_owned()),
            download_status: "READY".to_owned(),
            last_accessed_at_ms: 2_000,
            ..MediaCacheRow::default()
        })
        .await
        .expect("cache");
}

async fn assert_cancelled_empty_room(storage: &crate::storage::LocalStorage) {
    let cancelled = storage
        .writer()
        .cancel_pending_outbox_message(
            "cli-m1",
            Some("u1".to_owned()),
            Some("SEND_MEDIA".to_owned()),
        )
        .await
        .expect("cancel")
        .expect("cancelled info");
    assert_eq!(cancelled.conversation_id, "c-media");
    assert!(
        storage
            .reader()
            .get_ready_outbox_items(9_999, 10)
            .await
            .expect("r")
            .is_empty()
    );
    assert!(
        storage
            .reader()
            .get_message_by_client_id("c-media", "cli-m1")
            .await
            .expect("m")
            .is_none()
    );
    let conv_after = storage
        .reader()
        .get_conversation("c-media")
        .await
        .expect("c")
        .expect("e");
    assert_eq!(conv_after.last_message_preview, None);
}

#[tokio::test]
async fn bind_uploaded_media_and_cancel_pending_outbox_are_atomic_and_reset_empty_preview() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("writer_outbox_media.db");
    let storage = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop))
        .open_storage()
        .expect("open storage");
    seed_pending_media_for_writer_test(&storage).await;

    let bound = storage
        .writer()
        .bind_uploaded_media_to_outbox(
            "c-media",
            "cli-m1",
            "srv-media-99",
            r#"{"media":{"media_id":"srv-media-99"}}"#,
            vec![9, 8, 7],
        )
        .await
        .expect("bind");
    assert!(bound);
    let ready = storage
        .reader()
        .get_ready_outbox_items(9_999, 10)
        .await
        .expect("ready");
    assert_eq!(
        (ready.len(), ready[0].local_file_path.as_deref()),
        (1, None)
    );
    assert_eq!(ready[0].payload_blob, vec![9, 8, 7]);
    assert!(
        storage
            .reader()
            .get_media_cache_by_id("cli-m1")
            .await
            .expect("cache")
            .is_none()
    );

    assert_cancelled_empty_room(&storage).await;
    storage.writer().shutdown().await.expect("shutdown");
}
