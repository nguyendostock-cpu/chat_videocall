use std::sync::Arc;

use chrono::{DateTime, Duration, TimeZone, Utc};
use tempfile::{TempDir, tempdir};
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::{MAX_TEXT_BYTES, RuntimeConfig, RuntimeConfigStore};
use chat_common::error::ErrorCode;
use chat_common::storage::{LocalFsStorage, ObjectStorage as _};

use super::{
    DEFAULT_TOMBSTONE_RETENTION_DAYS, EditMessageInput, InMemoryMessageRecord,
    InMemoryTombstoneStore, PartitionPruneWindow, RevokeMessageInput, TombstoneService,
};
use crate::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _};
use crate::seq_allocator::MessageKind;

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct TombstoneFixture {
    _dir: TempDir,
    local_fs: Arc<LocalFsStorage>,
    broker: Arc<InProcessBroker>,
    service: TombstoneService<InMemoryTombstoneStore>,
}

fn utc_dt(
    year: i32,
    month: u32,
    day: u32,
    h: u32,
    m: u32,
    s: u32,
) -> Result<DateTime<Utc>, String> {
    Utc.with_ymd_and_hms(year, month, day, h, m, s)
        .single()
        .ok_or_else(|| "invalid UTC date".to_owned())
}

fn build_fixture(
    now: DateTime<Utc>,
    store: InMemoryTombstoneStore,
) -> Result<TombstoneFixture, Box<dyn std::error::Error>> {
    let dir = tempdir()?;
    let local_fs = Arc::new(LocalFsStorage::new(dir.path(), "https://chat.local"));
    let broker = Arc::new(InProcessBroker::default());
    let config_store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default())?);
    let clock = Arc::new(FixedClock::new(now));
    let service = TombstoneService::new(
        store,
        Arc::clone(&local_fs) as Arc<dyn chat_common::storage::ObjectStorage>,
        Arc::clone(&broker) as Arc<dyn crate::broker::MessageBroker>,
        config_store,
        clock,
        DEFAULT_TOMBSTONE_RETENTION_DAYS,
    );
    Ok(TombstoneFixture {
        _dir: dir,
        local_fs,
        broker,
        service,
    })
}

fn sample_record(
    conv_id: Uuid,
    seq_id: u64,
    created_at: DateTime<Utc>,
    server_msg_id: Uuid,
    sender_id: Uuid,
    msg_type: MessageKind,
) -> InMemoryMessageRecord {
    InMemoryMessageRecord {
        conversation_id: conv_id,
        timeline_epoch: 1,
        seq_id,
        created_at,
        server_msg_id,
        sender_id,
        msg_type,
        body_text: (msg_type == MessageKind::Text).then(|| "old text".to_owned()),
        media_id: (msg_type == MessageKind::Media).then(Uuid::now_v7),
        media_object_key: None,
        media_thumbnail_object_key: None,
        edited_at: None,
        revoked_at: None,
    }
}

fn edit_input(
    conv_id: Uuid,
    msg_id: Uuid,
    seq_id: u64,
    created_at: DateTime<Utc>,
    body: String,
) -> EditMessageInput {
    EditMessageInput {
        conversation_id: conv_id,
        server_msg_id: msg_id,
        timeline_epoch: 1,
        seq_id,
        original_created_at_ms: created_at.timestamp_millis(),
        new_body_text: body,
    }
}

#[test]
fn partition_prune_window_computes_exact_minus_1d_to_plus_2d_utc_day_bounds() -> TestResult {
    // Arrange: timestamp near midnight 2026-11-22 23:59:59.500Z
    let ts = utc_dt(2026, 11, 22, 23, 59, 59)? + Duration::milliseconds(500);

    // Act
    let window = PartitionPruneWindow::from_created_at_ms(ts.timestamp_millis())?;

    // Assert
    assert_eq!(window.start_inclusive, utc_dt(2026, 11, 21, 0, 0, 0)?);
    assert_eq!(window.end_exclusive, utc_dt(2026, 11, 24, 0, 0, 0)?);
    assert!(window.contains(ts));
    assert!(!window.contains(utc_dt(2026, 11, 24, 0, 0, 0)?));
    Ok(())
}

#[tokio::test]
async fn edit_message_within_24h_updates_text_and_publishes_broker_event() -> TestResult {
    // Arrange
    let created_at = utc_dt(2026, 11, 22, 10, 0, 0)?;
    let conv_id = Uuid::now_v7();
    let author_id = Uuid::now_v7();
    let msg_id = Uuid::now_v7();
    let store = InMemoryTombstoneStore::new();
    store.insert_member(conv_id, author_id, "MEMBER").await;
    store
        .insert_message(sample_record(
            conv_id,
            42,
            created_at,
            msg_id,
            author_id,
            MessageKind::Text,
        ))
        .await;

    let fx = build_fixture(created_at + Duration::hours(2), store)?;
    let mut sub = fx
        .broker
        .subscribe(BrokerTopic::Conversation(conv_id))
        .await?;
    let input = edit_input(conv_id, msg_id, 42, created_at, "edited body".to_owned());

    // Act
    let outcome = fx.service.edit_message(author_id, &input).await?;
    let delivered = sub
        .recv()
        .await
        .map_err(|e| format!("broker recv error: {e:?}"))?;

    // Assert
    assert_eq!(outcome.new_body_text, "edited body");
    assert_eq!(outcome.edited_at, created_at + Duration::hours(2));
    assert!(matches!(
        delivered.event,
        BrokerEvent::MessageEdited(ev) if ev.new_body_text == "edited body" && ev.server_msg_id == msg_id.to_string()
    ));
    Ok(())
}

async fn seed_edit_rejection_store(
    conv_id: Uuid,
    author_id: Uuid,
    text_msg_id: Uuid,
    media_msg_id: Uuid,
    created_at: DateTime<Utc>,
    recent_at: DateTime<Utc>,
) -> InMemoryTombstoneStore {
    let store = InMemoryTombstoneStore::new();
    store.insert_member(conv_id, author_id, "MEMBER").await;
    store
        .insert_message(sample_record(
            conv_id,
            1,
            created_at,
            text_msg_id,
            author_id,
            MessageKind::Text,
        ))
        .await;
    store
        .insert_message(sample_record(
            conv_id,
            2,
            recent_at,
            media_msg_id,
            author_id,
            MessageKind::Media,
        ))
        .await;
    store
}

#[tokio::test]
async fn edit_message_past_edit_window_or_non_text_or_oversized_is_rejected() -> TestResult {
    // Arrange
    let created_at = utc_dt(2026, 11, 20, 10, 0, 0)?;
    let recent_at = created_at + Duration::seconds(86_300);
    let (conv_id, author_id) = (Uuid::now_v7(), Uuid::now_v7());
    let (text_msg_id, media_msg_id) = (Uuid::now_v7(), Uuid::now_v7());
    let store = seed_edit_rejection_store(
        conv_id,
        author_id,
        text_msg_id,
        media_msg_id,
        created_at,
        recent_at,
    )
    .await;
    let fx = build_fixture(created_at + Duration::seconds(86_401), store)?;

    // Act
    let expired_req = edit_input(conv_id, text_msg_id, 1, created_at, "too late".to_owned());
    let non_text_req = edit_input(conv_id, media_msg_id, 2, recent_at, "media".to_owned());
    let huge = "a".repeat(MAX_TEXT_BYTES as usize + 1);
    let oversized_req = edit_input(conv_id, text_msg_id, 1, created_at, huge);

    let expired_err = fx.service.edit_message(author_id, &expired_req).await;
    let non_text_err = fx.service.edit_message(author_id, &non_text_req).await;
    let oversized_err = fx.service.edit_message(author_id, &oversized_req).await;

    // Assert
    assert_eq!(
        expired_err.err().map(|e| e.error_code()),
        Some(ErrorCode::Forbidden)
    );
    assert_eq!(
        non_text_err.err().map(|e| e.error_code()),
        Some(ErrorCode::InvalidInput)
    );
    assert_eq!(
        oversized_err.err().map(|e| e.error_code()),
        Some(ErrorCode::PayloadTooLarge)
    );
    Ok(())
}

async fn setup_media_revoke_fixture(
    conv_id: Uuid,
    admin_id: Uuid,
    msg_id: Uuid,
    created_at: DateTime<Utc>,
    revoked_at: DateTime<Utc>,
    keys: (&str, &str),
) -> Result<TombstoneFixture, Box<dyn std::error::Error>> {
    let author_id = Uuid::now_v7();
    let store = InMemoryTombstoneStore::new();
    store.insert_member(conv_id, author_id, "MEMBER").await;
    store.insert_member(conv_id, admin_id, "ADMIN").await;
    store
        .insert_message(InMemoryMessageRecord {
            timeline_epoch: 2,
            media_object_key: Some(keys.0.to_owned()),
            media_thumbnail_object_key: Some(keys.1.to_owned()),
            ..sample_record(
                conv_id,
                99,
                created_at,
                msg_id,
                author_id,
                MessageKind::Media,
            )
        })
        .await;
    let fx = build_fixture(revoked_at, store)?;
    fx.local_fs.write_bytes(keys.0, b"main-image-bytes").await?;
    fx.local_fs
        .write_bytes(keys.1, b"thumb-image-bytes")
        .await?;
    Ok(fx)
}

#[tokio::test]
async fn revoke_media_message_prunes_partition_deletes_main_and_thumb_and_writes_tombstone()
-> TestResult {
    // Arrange
    let created_at = utc_dt(2026, 11, 22, 8, 30, 0)?;
    let revoked_at = utc_dt(2026, 11, 22, 9, 0, 0)?;
    let (conv_id, admin_id, msg_id) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let (main_key, thumb_key) = ("msg/2026-11-22/media-1", "msg/2026-11-22/media-1_thumb");
    let fx = setup_media_revoke_fixture(
        conv_id,
        admin_id,
        msg_id,
        created_at,
        revoked_at,
        (main_key, thumb_key),
    )
    .await?;
    let mut sub = fx
        .broker
        .subscribe(BrokerTopic::Conversation(conv_id))
        .await?;
    let valid_req = RevokeMessageInput {
        conversation_id: conv_id,
        server_msg_id: msg_id,
        timeline_epoch: 2,
        seq_id: 99,
        original_created_at_ms: created_at.timestamp_millis(),
    };
    let wrong_day_req = RevokeMessageInput {
        original_created_at_ms: (created_at + Duration::days(5)).timestamp_millis(),
        ..valid_req
    };

    // Act
    let outsider_res = fx.service.revoke_message(Uuid::now_v7(), &valid_req).await;
    let wrong_part_res = fx.service.revoke_message(admin_id, &wrong_day_req).await;
    let revoked = fx.service.revoke_message(admin_id, &valid_req).await?;
    let delivered = sub
        .recv()
        .await
        .map_err(|e| format!("broker recv error: {e:?}"))?;

    // Assert
    assert_eq!(
        outsider_res.err().map(|e| e.error_code()),
        Some(ErrorCode::Forbidden)
    );
    assert_eq!(
        wrong_part_res.err().map(|e| e.error_code()),
        Some(ErrorCode::NotFound)
    );
    assert_eq!(revoked.tombstone.tombstone_id, 1);
    assert_eq!(revoked.tombstone.seq_id, 99);
    assert_eq!(revoked.tombstone.timeline_epoch, 2);
    assert_eq!(
        revoked.deleted_media_keys,
        vec![main_key.to_owned(), thumb_key.to_owned()]
    );
    assert!(fx.local_fs.head_object(main_key).await?.is_none());
    assert!(fx.local_fs.head_object(thumb_key).await?.is_none());
    assert!(matches!(
        delivered.event,
        BrokerEvent::MessageRevoked(ev)
            if ev.tombstone.as_ref().is_some_and(|t| t.tombstone_id == 1 && t.server_msg_id == msg_id.to_string())
    ));
    Ok(())
}
