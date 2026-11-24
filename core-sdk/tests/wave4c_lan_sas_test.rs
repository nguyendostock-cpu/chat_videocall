//! Wave 4C.1A integration tests: LAN QR `0.0.0.0` bind, matching X25519 SAS probe, `60%` resume,
//! and `DeviceKeyStore` persistent serialization across restarts (`BLK-G3-P4-02`, `BLK-G3-P4-01`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use tempfile::tempdir;

use core_sdk::backup_transfer::{
    EphemeralKeyPair, LAN_SAS_PROBE_SENTINEL, LanReceiveOptions, LanReceiveOutcome,
    LanTransferSender, QrPairingPayload, detect_local_lan_ipv4, probe_lan_transfer_sas,
    receive_lan_transfer_with_keypair,
};
use core_sdk::e2ee::DeviceKeyStore;
use core_sdk::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, LocalStorage,
    NewMessageRecord,
};

async fn seed_lan_messages(storage: &LocalStorage, count: i64) {
    storage
        .writer()
        .upsert_conversation(ConversationRow {
            id: "conv-lan".to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("LAN Room".to_owned()),
            avatar_media_id: None,
            my_role: "MEMBER".to_owned(),
            current_epoch: 1,
            server_head_seq: count,
            last_read_seq_id: 0,
            unread_count: 0,
            muted_until_ms: None,
            last_message_preview: None,
            last_message_at_ms: None,
            updated_at_ms: 1_760_000_000_000,
        })
        .await
        .expect("conv");
    for i in 1..=count {
        let _ = storage
            .writer()
            .insert_message(NewMessageRecord {
                server_msg_id: Some(format!("srv-lan-{i}")),
                client_msg_id: format!("cli-lan-{i}"),
                conversation_id: "conv-lan".to_owned(),
                timeline_epoch: 1,
                seq_id: Some(i),
                seq_sub_order: 0,
                sender_id: "u-alice".to_owned(),
                msg_type: "TEXT".to_owned(),
                body_text: Some(format!("payload-{i}-{}", "x".repeat(400))),
                media_id: None,
                reply_to_msg_id: None,
                metadata_json: "{}".to_owned(),
                send_status: "SENT".to_owned(),
                edited_at_ms: None,
                revoked_at_ms: None,
                created_at_ms: 1_760_000_000_000 + i,
            })
            .await
            .expect("insert");
    }
}

async fn run_receiver_split_and_resume(
    fac_b: &DbConnectionFactory,
    qr: &QrPairingPayload,
    kp: EphemeralKeyPair,
    sas: &str,
) {
    let split = (qr.total_chunks * 3 / 5).max(1);
    let paused = receive_lan_transfer_with_keypair(
        fac_b,
        qr,
        &LanReceiveOptions {
            extra_tombstones: Vec::new(),
            max_chunks_this_attempt: Some(split),
            now_ms: 1_760_000_200_000,
        },
        Some(kp.clone()),
    )
    .await
    .expect("pause");
    assert!(matches!(
        paused,
        LanReceiveOutcome::PausedAtCheckpoint { ref sas_code, completed_chunks, .. }
            if sas_code == sas && completed_chunks == split
    ));

    let done = receive_lan_transfer_with_keypair(
        fac_b,
        qr,
        &LanReceiveOptions {
            extra_tombstones: Vec::new(),
            max_chunks_this_attempt: None,
            now_ms: 1_760_000_300_000,
        },
        Some(kp),
    )
    .await
    .expect("resume");
    assert!(matches!(
        done,
        LanReceiveOutcome::Completed { ref sas_code, resumed_from_chunk, ref report, .. }
            if sas_code == sas && resumed_from_chunk == split && report.messages_inserted == 60
    ));
}

#[tokio::test]
async fn lan_transfer_wildcard_bind_matching_sas_and_resume_from_60_percent() {
    let dir = tempdir().expect("tempdir");
    let fac_a = DbConnectionFactory::new(DbConfig::new(
        dir.path().join("a.db"),
        DeviceMemoryProfile::Desktop,
    ));
    let fac_b = DbConnectionFactory::new(DbConfig::new(
        dir.path().join("b.db"),
        DeviceMemoryProfile::Desktop,
    ));
    let db_a = fac_a.open_storage().expect("open a");
    let _db_b = fac_b.open_storage().expect("open b");
    seed_lan_messages(&db_a, 60).await;

    let sender = Arc::new(
        LanTransferSender::bind_and_prepare(&fac_a, "0.0.0.0:0", 4_096, 1_760_000_100_000)
            .await
            .expect("bind wildcard"),
    );
    let qr = sender.qr_payload().clone();
    let adv: SocketAddr = qr.lan_addr.parse().expect("addr");
    assert!(!adv.ip().is_unspecified() && adv.ip() == IpAddr::V4(detect_local_lan_ipv4()));
    assert!(qr.total_chunks >= 5);

    let sender_task = tokio::spawn({
        let s = Arc::clone(&sender);
        async move {
            (
                s.serve_next_connection().await.expect("probe"),
                s.serve_next_connection().await.expect("part1"),
                s.serve_next_connection().await.expect("part2"),
            )
        }
    });

    let kp = EphemeralKeyPair::generate().expect("kp");
    let sas = probe_lan_transfer_sas(&qr, &kp).await.expect("probe sas");
    run_receiver_split_and_resume(&fac_b, &qr, kp, &sas).await;

    let (probe_out, first_part, second_part) = sender_task.await.expect("join");
    assert_eq!(probe_out.resumed_from_chunk, LAN_SAS_PROBE_SENTINEL);
    assert_eq!(probe_out.sas_code, sas);
    assert!(!first_part.completed && second_part.completed && second_part.sas_code == sas);
}

#[test]
fn device_key_store_persists_and_restores_identical_identity_keys() {
    let orig = DeviceKeyStore::generate("dev-real-uuid-1", 10).expect("generate");
    let json = orig.to_secret_json().expect("serialize");
    let restored = DeviceKeyStore::from_secret_json(&json).expect("restore");

    assert_eq!(restored.device_id(), "dev-real-uuid-1");
    assert_eq!(
        restored.identity().signing_public_bytes(),
        orig.identity().signing_public_bytes()
    );
    assert_eq!(
        restored.identity().dh_public_bytes(),
        orig.identity().dh_public_bytes()
    );
    assert_eq!(restored.available_one_time_prekeys(), 10);
}
