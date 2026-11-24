//! Unit tests for Low-Disk `< 50 MiB` LRU `media_cache` eviction (`US-031` AC#3).

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::tempdir;

use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LOW_DISK_THRESHOLD_BYTES,
    LocalStorage, LowDiskPolicy, LruMediaCandidate, MediaCacheRow, NewMessageRecord,
    evict_lru_media_if_low_disk, plan_lru_eviction,
};

use super::{HINT_LOW_DISK_CRITICAL, HINT_LOW_DISK_MEDIA_EVICTED};

struct LowDiskFixture {
    storage: LocalStorage,
    old_file: PathBuf,
    old_thumb: PathBuf,
    new_file: PathBuf,
}

async fn seed_low_disk_messages(storage: &LocalStorage) {
    storage
        .writer()
        .upsert_conversation(ConversationRow {
            id: "c-lowdisk".to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("Storage Guard".to_owned()),
            avatar_media_id: None,
            my_role: "OWNER".to_owned(),
            current_epoch: 1,
            server_head_seq: 1,
            last_read_seq_id: 1,
            unread_count: 0,
            muted_until_ms: None,
            last_message_preview: None,
            last_message_at_ms: Some(1_000),
            updated_at_ms: 1_000,
        })
        .await
        .expect("upsert conv");
    storage
        .writer()
        .insert_message(NewMessageRecord {
            server_msg_id: Some("srv-text-keep".to_owned()),
            client_msg_id: "cli-text-keep".to_owned(),
            conversation_id: "c-lowdisk".to_owned(),
            timeline_epoch: 1,
            seq_id: Some(1),
            seq_sub_order: 0,
            sender_id: "u1".to_owned(),
            msg_type: "TEXT".to_owned(),
            body_text: Some("Tin nhắn văn bản quan trọng phải giữ nguyên".to_owned()),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: "{}".to_owned(),
            send_status: "SENT".to_owned(),
            edited_at_ms: None,
            revoked_at_ms: None,
            created_at_ms: 1_000,
        })
        .await
        .expect("insert text msg");
}

async fn seed_low_disk_fixture(root: &Path) -> LowDiskFixture {
    let cache_dir = root.join("media_cache");
    fs::create_dir_all(&cache_dir).expect("create cache dir");
    let (old_file, old_thumb, new_file) = (
        cache_dir.join("old.bin"),
        cache_dir.join("old_thumb.jpg"),
        cache_dir.join("new.bin"),
    );
    fs::write(&old_file, vec![0xAA_u8; 2 * 1024 * 1024]).expect("write old media");
    fs::write(&old_thumb, vec![0xBB_u8; 256 * 1024]).expect("write old thumb");
    fs::write(&new_file, vec![0xCC_u8; 512 * 1024]).expect("write new media");

    let storage = DbConnectionFactory::new(DbConfig::new(
        root.join("low_disk.db"),
        DeviceMemoryProfile::Mobile,
    ))
    .open_storage()
    .expect("open storage");
    seed_low_disk_messages(&storage).await;

    let entries = [
        (
            "media-old",
            "old.bin",
            2 * 1024 * 1024,
            &old_file,
            Some(&old_thumb),
            1_000,
        ),
        ("media-new", "new.bin", 512 * 1024, &new_file, None, 9_000),
    ];
    for (id, name, sz, path, thumb, ts) in entries {
        storage
            .writer()
            .upsert_media_cache(MediaCacheRow {
                media_id: id.to_owned(),
                conversation_id: "c-lowdisk".to_owned(),
                file_name: name.to_owned(),
                mime_type: "application/octet-stream".to_owned(),
                size_bytes: sz,
                width: None,
                height: None,
                local_path: Some(path.to_string_lossy().into_owned()),
                thumbnail_path: thumb.map(|p| p.to_string_lossy().into_owned()),
                download_status: "READY".to_owned(),
                last_accessed_at_ms: ts,
            })
            .await
            .expect("upsert cache");
    }

    LowDiskFixture {
        storage,
        old_file,
        old_thumb,
        new_file,
    }
}

#[test]
fn plan_lru_eviction_skips_when_disk_above_50_mib_and_picks_oldest_first_when_low() {
    // Arrange
    let policy = LowDiskPolicy {
        threshold_bytes: LOW_DISK_THRESHOLD_BYTES,
        target_free_bytes: 55 * 1024 * 1024,
        max_evict_per_pass: 10,
    };
    let candidates = vec![
        LruMediaCandidate {
            media_id: "m-new".to_owned(),
            size_bytes: 10 * 1024 * 1024,
            last_accessed_at_ms: 3_000,
            local_path: None,
            thumbnail_path: None,
        },
        LruMediaCandidate {
            media_id: "m-oldest".to_owned(),
            size_bytes: 8 * 1024 * 1024,
            last_accessed_at_ms: 1_000,
            local_path: None,
            thumbnail_path: None,
        },
        LruMediaCandidate {
            media_id: "m-mid".to_owned(),
            size_bytes: 8 * 1024 * 1024,
            last_accessed_at_ms: 2_000,
            local_path: None,
            thumbnail_path: None,
        },
    ];

    // Act
    let healthy = plan_lru_eviction(&candidates, LOW_DISK_THRESHOLD_BYTES, policy);
    let evicted = plan_lru_eviction(&candidates, 42 * 1024 * 1024, policy);

    // Assert
    assert!(healthy.is_empty());
    assert_eq!(evicted.len(), 2);
    assert_eq!(evicted[0].media_id, "m-oldest");
    assert_eq!(evicted[1].media_id, "m-mid");
}

#[tokio::test]
async fn low_disk_eviction_deletes_lru_media_files_and_preserves_100_percent_text_messages() {
    // Arrange
    let dir = tempdir().expect("tempdir");
    let fx = seed_low_disk_fixture(dir.path()).await;
    let policy = LowDiskPolicy {
        threshold_bytes: LOW_DISK_THRESHOLD_BYTES,
        target_free_bytes: 51 * 1024 * 1024,
        max_evict_per_pass: 100,
    };

    // Act
    let warning = evict_lru_media_if_low_disk(&fx.storage, 49 * 1024 * 1024, policy)
        .await
        .expect("evict")
        .expect("warning must be emitted");
    let critical = evict_lru_media_if_low_disk(&fx.storage, 10 * 1024 * 1024, policy)
        .await
        .expect("evict critical")
        .expect("critical warning");
    let text_msg = fx
        .storage
        .reader()
        .get_message_by_server_id("c-lowdisk", "srv-text-keep")
        .await
        .expect("read text msg");
    let remaining = fx
        .storage
        .reader()
        .list_lru_ready_media(10)
        .await
        .expect("list");
    fx.storage.writer().shutdown().await.expect("shutdown");

    // Assert
    assert_eq!(warning.evicted_entries, 1);
    assert!(!warning.still_low);
    assert_eq!(warning.user_hint_key, HINT_LOW_DISK_MEDIA_EVICTED);
    assert!(!fx.old_file.exists() && !fx.old_thumb.exists());
    assert_eq!(critical.evicted_entries, 1);
    assert!(critical.still_low);
    assert_eq!(critical.user_hint_key, HINT_LOW_DISK_CRITICAL);
    assert!(!fx.new_file.exists() && remaining.is_empty());
    assert_eq!(
        text_msg.and_then(|m| m.body_text).as_deref(),
        Some("Tin nhắn văn bản quan trọng phải giữ nguyên")
    );
}
