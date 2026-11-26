//! Unit tests for Low-Disk `< 50 MiB` recoverable LRU `media_cache` eviction (`US-031`, `STO-02/03`).

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::tempdir;

use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LOW_DISK_THRESHOLD_BYTES,
    LocalStorage, LowDiskPolicy, LruMediaCandidate, MediaCacheRow, NewMessageRecord,
    evict_lru_media_if_low_disk, plan_lru_eviction,
};

use super::{HINT_LOW_DISK_CRITICAL, HINT_LOW_DISK_MEDIA_EVICTED};

const TEST_NOW_MS: i64 = 1_760_000_000_000;
const RECOVERABLE_EXPIRES_MS: i64 = TEST_NOW_MS + 10 * 86_400_000;
const EXPIRED_LOCAL_ONLY_MS: i64 = TEST_NOW_MS - 86_400_000;

struct LowDiskFixture {
    storage: LocalStorage,
    cache_dir: PathBuf,
    old_file: PathBuf,
    old_thumb: PathBuf,
    new_file: PathBuf,
    local_only_file: PathBuf,
    external_user_file: PathBuf,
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

fn make_cache_row(
    media_id: &str,
    file_name: &str,
    size_bytes: i64,
    local_path: &Path,
    thumbnail_path: Option<&Path>,
    last_accessed_at_ms: i64,
    expires_at_ms: i64,
) -> MediaCacheRow {
    MediaCacheRow {
        media_id: media_id.to_owned(),
        conversation_id: Some("c-lowdisk".to_owned()),
        file_name: file_name.to_owned(),
        size_bytes,
        local_path: Some(local_path.to_string_lossy().into_owned()),
        thumbnail_path: thumbnail_path.map(|p| p.to_string_lossy().into_owned()),
        download_status: "READY".to_owned(),
        last_accessed_at_ms,
        expires_at_ms: Some(expires_at_ms),
        ..MediaCacheRow::default()
    }
}

async fn seed_low_disk_fixture(root: &Path) -> LowDiskFixture {
    let cache_dir = root.join("media_cache");
    let external_dir = root.join("user_documents");
    fs::create_dir_all(&cache_dir).expect("create cache dir");
    fs::create_dir_all(&external_dir).expect("create external dir");

    let fx = LowDiskFixture {
        storage: DbConnectionFactory::new(DbConfig::new(
            root.join("low_disk.db"),
            DeviceMemoryProfile::Mobile,
        ))
        .open_storage()
        .expect("open storage"),
        old_file: cache_dir.join("old.bin"),
        old_thumb: cache_dir.join("old_thumb.jpg"),
        new_file: cache_dir.join("new.bin"),
        local_only_file: cache_dir.join("over_14d.bin"),
        external_user_file: external_dir.join("user_original.pdf"),
        cache_dir,
    };
    write_and_register_fixture_files(&fx).await;
    fx
}

async fn write_and_register_fixture_files(fx: &LowDiskFixture) {
    fs::write(&fx.old_file, vec![0xAA_u8; 2 * 1024 * 1024]).expect("write old media");
    fs::write(&fx.old_thumb, vec![0xBB_u8; 256 * 1024]).expect("write old thumb");
    fs::write(&fx.new_file, vec![0xCC_u8; 512 * 1024]).expect("write new media");
    fs::write(&fx.local_only_file, vec![0xDD_u8; 512 * 1024]).expect("write local only");
    fs::write(&fx.external_user_file, b"precious-user-file").expect("write external");
    seed_low_disk_messages(&fx.storage).await;

    let rows = [
        make_cache_row(
            "media-local-only",
            "over_14d.bin",
            512 * 1024,
            &fx.local_only_file,
            None,
            500,
            EXPIRED_LOCAL_ONLY_MS,
        ),
        make_cache_row(
            "media-old",
            "old.bin",
            2 * 1024 * 1024,
            &fx.old_file,
            Some(&fx.old_thumb),
            1_000,
            RECOVERABLE_EXPIRES_MS,
        ),
        make_cache_row(
            "media-new",
            "new.bin",
            512 * 1024,
            &fx.new_file,
            None,
            9_000,
            RECOVERABLE_EXPIRES_MS,
        ),
        make_cache_row(
            "media-legacy-outside",
            "user_original.pdf",
            128 * 1024,
            &fx.external_user_file,
            None,
            9_500,
            RECOVERABLE_EXPIRES_MS,
        ),
    ];
    for row in rows {
        fx.storage
            .writer()
            .upsert_media_cache(row)
            .await
            .expect("upsert cache");
    }
}

#[test]
fn plan_lru_eviction_skips_when_disk_above_50_mib_and_picks_oldest_first_when_low() {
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

    let healthy = plan_lru_eviction(&candidates, LOW_DISK_THRESHOLD_BYTES, policy);
    let evicted = plan_lru_eviction(&candidates, 42 * 1024 * 1024, policy);

    assert!(healthy.is_empty());
    assert_eq!(evicted.len(), 2);
    assert_eq!(evicted[0].media_id, "m-oldest");
    assert_eq!(evicted[1].media_id, "m-mid");
}

#[tokio::test]
async fn low_disk_eviction_only_deletes_recoverable_sandboxed_media_and_preserves_text_and_over_14d()
 {
    let dir = tempdir().expect("tempdir");
    let fx = seed_low_disk_fixture(dir.path()).await;
    let policy = LowDiskPolicy {
        threshold_bytes: LOW_DISK_THRESHOLD_BYTES,
        target_free_bytes: 51 * 1024 * 1024,
        max_evict_per_pass: 100,
    };

    let warning = evict_lru_media_if_low_disk(
        &fx.storage,
        &fx.cache_dir,
        49 * 1024 * 1024,
        policy,
        TEST_NOW_MS,
    )
    .await
    .expect("evict")
    .expect("warning");
    let critical = evict_lru_media_if_low_disk(
        &fx.storage,
        &fx.cache_dir,
        10 * 1024 * 1024,
        policy,
        TEST_NOW_MS,
    )
    .await
    .expect("evict critical")
    .expect("critical");

    assert_eq!(
        (
            warning.evicted_entries,
            warning.still_low,
            warning.user_hint_key,
        ),
        (1, false, HINT_LOW_DISK_MEDIA_EVICTED)
    );
    assert!(!fx.old_file.exists() && !fx.old_thumb.exists());
    assert_eq!(
        (
            critical.evicted_entries,
            critical.still_low,
            critical.user_hint_key,
        ),
        (2, true, HINT_LOW_DISK_CRITICAL)
    );
    assert!(!fx.new_file.exists());
    assert!(fx.external_user_file.exists());
    assert!(fx.local_only_file.exists());
    assert_post_eviction_db_state(&fx.storage).await;
    fx.storage.writer().shutdown().await.expect("shutdown");
}

async fn assert_post_eviction_db_state(storage: &LocalStorage) {
    let text_msg = storage
        .reader()
        .get_message_by_server_id("c-lowdisk", "srv-text-keep")
        .await
        .expect("read text msg");
    let legacy_row = storage
        .reader()
        .get_media_cache_by_id("media-legacy-outside")
        .await
        .expect("read legacy")
        .expect("legacy row");
    let remaining = storage
        .reader()
        .list_lru_ready_media(10)
        .await
        .expect("list");
    assert_eq!(legacy_row.local_path, None);
    assert_eq!(legacy_row.download_status, "NOT_DOWNLOADED");
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].media_id, "media-local-only");
    assert_eq!(
        text_msg.and_then(|m| m.body_text).as_deref(),
        Some("Tin nhắn văn bản quan trọng phải giữ nguyên")
    );
}
