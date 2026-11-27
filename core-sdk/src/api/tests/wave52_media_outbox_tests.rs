//! Wave 5.2 `M2` E2E tests for Offline-First `SEND_MEDIA` outbox, EXIF/HD orientation, GIF 10-byte
//! support (`has_thumbnail = false`), real `timeline_epoch`, and synchronous `cancel_media_transfer`.

use image::{ImageBuffer, Rgb};
use tempfile::TempDir;

use crate::storage::{ConversationRow, SyncStateRow};

use super::super::dto::ClientPlatform;
use super::super::media::{cancel_media_transfer, send_media_file_with_options};
use super::super::runtime::get_runtime;
use super::super::system::{init_core_sdk, shutdown_core_sdk};
use super::fixtures::{runtime_test_lock, sample_config};

async fn seed_empty_room_with_epoch(conv_id: &str, epoch: i64) {
    let rt = get_runtime().expect("runtime");
    rt.storage()
        .writer()
        .upsert_conversation(ConversationRow {
            id: conv_id.to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("Offline Media Room".to_owned()),
            avatar_media_id: None,
            my_role: "OWNER".to_owned(),
            current_epoch: epoch,
            server_head_seq: 0,
            last_read_seq_id: 0,
            unread_count: 0,
            muted_until_ms: None,
            last_message_preview: None,
            last_message_at_ms: None,
            updated_at_ms: 1_000,
        })
        .await
        .expect("seed conv");
    rt.storage()
        .writer()
        .upsert_sync_state(SyncStateRow {
            conversation_id: conv_id.to_owned(),
            timeline_epoch: epoch,
            local_last_seq: 0,
            gap_fill_from_seq: None,
            gap_fill_to_seq: None,
            sync_status: "IDLE".to_owned(),
            last_synced_at_ms: 1_000,
        })
        .await
        .expect("seed sync_state");
}

async fn assert_offline_staged_state(client_msg_id: &str) -> String {
    let rt = get_runtime().expect("rt");
    let outbox = rt
        .storage()
        .reader()
        .get_ready_outbox_items(i64::MAX, 10)
        .await
        .expect("outbox");
    assert_eq!(
        (outbox.len(), outbox[0].payload_type.as_str()),
        (1, "SEND_MEDIA")
    );
    let staged_path = outbox[0].local_file_path.clone().expect("local_file_path");
    assert!(std::path::Path::new(&staged_path).exists());

    let temp_cache = rt
        .storage()
        .reader()
        .get_media_cache_by_id(client_msg_id)
        .await
        .expect("cache")
        .expect("temp cache row");
    assert_eq!(temp_cache.local_path.as_deref(), Some(staged_path.as_str()));
    assert!(temp_cache.thumbnail_path.is_some());
    staged_path
}

#[tokio::test]
async fn send_media_offline_returns_at_0ms_with_real_epoch_and_cancel_cleans_up_empty_room() {
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    init_core_sdk(sample_config(&temp, ClientPlatform::Windows))
        .await
        .expect("init");
    seed_empty_room_with_epoch("conv-off-1", 4).await;

    let src_img = temp.path().join("photo.png");
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
        ImageBuffer::from_fn(320, 200, |x, y| Rgb([(x % 255) as u8, (y % 255) as u8, 50]));
    img.save(&src_img).expect("save png");

    let dto = send_media_file_with_options(
        "conv-off-1".to_owned(),
        src_img.to_string_lossy().into_owned(),
        Some("Ảnh offline".to_owned()),
        false,
    )
    .await
    .expect("offline send_media must succeed at 0ms");
    let client_msg_id = dto.client_msg_id.clone().expect("client_msg_id");
    assert_eq!(
        (dto.send_status.as_str(), dto.timeline_epoch),
        ("SENDING", 4)
    );
    assert_eq!(dto.media_id.as_deref(), Some(client_msg_id.as_str()));
    assert!(dto.media.as_ref().expect("media").has_thumbnail);

    let staged_path = assert_offline_staged_state(&client_msg_id).await;
    assert!(cancel_media_transfer(client_msg_id.clone()).expect("cancel"));

    let rt = get_runtime().expect("rt");
    assert!(
        rt.storage()
            .reader()
            .get_ready_outbox_items(i64::MAX, 10)
            .await
            .expect("o")
            .is_empty()
    );
    assert!(
        rt.storage()
            .reader()
            .get_message_by_client_id("conv-off-1", &client_msg_id)
            .await
            .expect("m")
            .is_none()
    );
    assert!(!std::path::Path::new(&staged_path).exists());
    let conv = rt
        .storage()
        .reader()
        .get_conversation("conv-off-1")
        .await
        .expect("c")
        .expect("e");
    assert_eq!(conv.last_message_preview, None);
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn send_gif_offline_stages_as_image_with_has_thumbnail_false() {
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    init_core_sdk(sample_config(&temp, ClientPlatform::Windows))
        .await
        .expect("init");
    seed_empty_room_with_epoch("conv-gif-1", 1).await;

    let gif_path = temp.path().join("wave.gif");
    let mut bytes = Vec::from(*b"GIF89a");
    bytes.extend_from_slice(&320_u16.to_le_bytes());
    bytes.extend_from_slice(&180_u16.to_le_bytes());
    bytes.extend_from_slice(&[0, 0, 0, 0x3B]);
    tokio::fs::write(&gif_path, bytes).await.expect("write gif");

    let dto = send_media_file_with_options(
        "conv-gif-1".to_owned(),
        gif_path.to_string_lossy().into_owned(),
        None,
        false,
    )
    .await
    .expect("offline send gif succeeds");

    let media = dto.media.expect("media metadata");
    assert_eq!(media.mime_type, "image/gif");
    assert_eq!((media.width, media.height), (320, 180));
    assert!(!media.has_thumbnail);

    shutdown_core_sdk().await.expect("shutdown");
}
