//! End-to-end integration tests for Phase 4 Safe-Rust E2EE (`X3DH`, `Double Ratchet`,
//! `Sender Keys`, 60-digit Safety Number, Key Change, `DecryptionDesync`, `SFrame` &
//! `ingest_ios_nse_spool` via `SqliteWriterHandle`) (`WP-34`, `US-033` AC#1–AC#4).

use tempfile::TempDir;

use core_sdk::e2ee::{
    DecryptionDesync, DesyncReason, DeviceKeyStore, DoubleRatchetSession,
    E2EE_STATE_DECRYPTION_DESYNC, E2eeCipherEnvelope, E2eeError, GroupSenderKeyStore,
    IdentityDescriptor, IdentityTrustStore, MessageDecryptOutcome, NseSpoolEntry,
    PeerIdentityTrustStatus, RatchetSessionMeta, RatchetSessionState, SAFETY_NUMBER_DIGITS,
    SecretKey32, SenderKeyDistribution, SframeDecryptor, SframeEncryptor, compute_safety_number,
    decrypt_ratchet_utf8, derive_sframe_key_material, ingest_ios_nse_spool_into_writer,
    parse_sframe_header, seal_ios_nse_spool_file, x3dh_initiate, x3dh_respond,
};
use core_sdk::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile, SqliteReadOnlyPool,
    SqliteWriterHandle, WriteBatchConfig,
};

fn build_meta(
    session_id: &str,
    local_dev: &str,
    peer_user: &str,
    peer_dev: &str,
) -> RatchetSessionMeta {
    RatchetSessionMeta {
        session_id: session_id.to_owned(),
        conversation_id: "dm-ab".to_owned(),
        local_device_id: local_dev.to_owned(),
        peer_user_id: peer_user.to_owned(),
        peer_device_id: peer_dev.to_owned(),
    }
}

fn build_spool_entry(seq: i64, created_ms: i64, body: &str) -> NseSpoolEntry {
    NseSpoolEntry {
        server_msg_id: format!("srv-{seq}"),
        client_msg_id: format!("cli-{seq}"),
        conversation_id: "conv-nse-1".to_owned(),
        timeline_epoch: 1,
        seq_id: seq,
        sender_id: "bob".to_owned(),
        msg_type: "TEXT".to_owned(),
        body_text: body.to_owned(),
        created_at_ms: created_ms,
        received_at_ms: created_ms + 10,
    }
}

fn establish_dm_sessions(
    session_id: &str,
    alice_keys: &DeviceKeyStore,
    bob_keys: &mut DeviceKeyStore,
) -> Result<(DoubleRatchetSession, DoubleRatchetSession), E2eeError> {
    let bob_bundle = bob_keys.export_prekey_bundle(true);
    let init = x3dh_initiate(alice_keys, &bob_bundle)?;
    let resp = x3dh_respond(bob_keys, &init.wire_metadata, init.used_opk_id)?;
    let alice = DoubleRatchetSession::init_initiator(
        build_meta(session_id, "alice-ios", "bob", "bob-macos"),
        init,
    )?;
    let bob = DoubleRatchetSession::init_responder(
        build_meta(session_id, "bob-macos", "alice", "alice-ios"),
        resp,
    );
    Ok((alice, bob))
}

#[test]
fn e2ee_1to1_x3dh_wire_envelope_out_of_order_and_safety_number() {
    // Arrange
    let alice_keys = DeviceKeyStore::generate("alice-ios", 10).unwrap();
    let mut bob_keys = DeviceKeyStore::generate("bob-macos", 10).unwrap();
    let bob_bundle = bob_keys.export_prekey_bundle(true);
    let sn_a = compute_safety_number(
        &IdentityDescriptor {
            user_id: "alice",
            identity_sign_pub: alice_keys.identity().signing_public_bytes(),
            identity_dh_pub: alice_keys.identity().dh_public_bytes(),
        },
        &IdentityDescriptor {
            user_id: "bob",
            identity_sign_pub: &bob_bundle.identity_sign_pub,
            identity_dh_pub: &bob_bundle.identity_dh_pub,
        },
    );
    let sn_b = compute_safety_number(
        &IdentityDescriptor {
            user_id: "bob",
            identity_sign_pub: bob_keys.identity().signing_public_bytes(),
            identity_dh_pub: bob_keys.identity().dh_public_bytes(),
        },
        &IdentityDescriptor {
            user_id: "alice",
            identity_sign_pub: alice_keys.identity().signing_public_bytes(),
            identity_dh_pub: alice_keys.identity().dh_public_bytes(),
        },
    );

    // Act — Alice encrypts 2 envelopes; Bob completes X3DH from wire & decrypts out of order
    let init = x3dh_initiate(&alice_keys, &bob_bundle).unwrap();
    let mut alice_dr = DoubleRatchetSession::init_initiator(
        build_meta("s-1", "alice-ios", "bob", "bob-macos"),
        init,
    )
    .unwrap();
    let w1 = alice_dr
        .encrypt("Xin chào Bob!".as_bytes())
        .unwrap()
        .encode_bytes()
        .unwrap();
    let w2 = alice_dr
        .encrypt("Tin thứ hai".as_bytes())
        .unwrap()
        .encode_bytes()
        .unwrap();

    let e1 = E2eeCipherEnvelope::decode_bytes(&w1).unwrap();
    let e2 = E2eeCipherEnvelope::decode_bytes(&w2).unwrap();
    let resp = x3dh_respond(&mut bob_keys, e1.x3dh.as_ref().unwrap(), e1.opk_id).unwrap();
    let mut bob_dr = DoubleRatchetSession::init_responder(
        build_meta("s-1", "bob-macos", "alice", "alice-ios"),
        resp,
    );
    let p2 = decrypt_ratchet_utf8(&mut bob_dr, &e2).unwrap();
    let p1 = decrypt_ratchet_utf8(&mut bob_dr, &e1).unwrap();

    // Assert
    assert_eq!(sn_a, sn_b);
    assert_eq!(sn_a.compact_digits().len(), SAFETY_NUMBER_DIGITS);
    assert!(!String::from_utf8_lossy(&w1).contains("Xin chào"));
    assert_eq!(p1.expose(), "Xin chào Bob!");
    assert_eq!(p2.expose(), "Tin thứ hai");
}

#[test]
fn e2ee_1to1_decryption_desync_returns_structured_rekey_and_recovers() {
    // Arrange
    let alice_keys = DeviceKeyStore::generate("alice-ios", 6).unwrap();
    let mut bob_keys = DeviceKeyStore::generate("bob-macos", 6).unwrap();
    let (_, mut bob_dr) = establish_dm_sessions("s-1", &alice_keys, &mut bob_keys).unwrap();

    let rogue_keys = DeviceKeyStore::generate("alice-ios", 2).unwrap();
    let rogue_init = x3dh_initiate(&rogue_keys, &bob_keys.export_prekey_bundle(false)).unwrap();
    let mut rogue_dr = DoubleRatchetSession::init_initiator(
        build_meta("s-stale", "alice-ios", "bob", "bob-macos"),
        rogue_init,
    )
    .unwrap();
    let bad_env = rogue_dr.encrypt(b"stale-session-payload").unwrap();

    // Act — stale packet triggers structured DecryptionDesync (never garbage text)
    let desync: DecryptionDesync = decrypt_ratchet_utf8(&mut bob_dr, &bad_env).unwrap_err();
    bob_dr.begin_rekey();
    let (mut alice_v2, mut bob_v2) =
        establish_dm_sessions("s-2", &alice_keys, &mut bob_keys).unwrap();
    let recovered_env = alice_v2.encrypt("Phiên đã khôi phục".as_bytes()).unwrap();
    let recovered = decrypt_ratchet_utf8(&mut bob_v2, &recovered_env).unwrap();

    // Assert
    assert!(desync.rekey_needed);
    assert_eq!(desync.placeholder_state, E2EE_STATE_DECRYPTION_DESYNC);
    assert_eq!(desync.reason, DesyncReason::AeadAuthenticationFailed);
    assert_eq!(bob_dr.state(), RatchetSessionState::Rekeying);
    assert_eq!(recovered.expose(), "Phiên đã khôi phục");
}

#[test]
fn e2ee_key_change_blocks_peer_until_acknowledged_and_verified() {
    // Arrange
    let alice_id = DeviceKeyStore::generate("alice-d1", 1).unwrap();
    let bob_v1 = DeviceKeyStore::generate("bob-d1", 1).unwrap();
    let bob_v2 = DeviceKeyStore::generate("bob-d1", 1).unwrap();
    let mut trust = IdentityTrustStore::new(
        "alice",
        *alice_id.identity().signing_public_bytes(),
        *alice_id.identity().dh_public_bytes(),
    );
    assert!(
        trust
            .observe_peer_identity(
                "bob",
                "bob-d1",
                *bob_v1.identity().signing_public_bytes(),
                *bob_v1.identity().dh_public_bytes(),
                100,
            )
            .is_none()
    );

    // Act — Bob reinstalls app -> KeyChangeEvent raised & sending blocked until acknowledged
    let kc = trust
        .observe_peer_identity(
            "bob",
            "bob-d1",
            *bob_v2.identity().signing_public_bytes(),
            *bob_v2.identity().dh_public_bytes(),
            200,
        )
        .expect("must emit KeyChangeEvent");
    let blocked = trust.ensure_trusted("bob", "bob-d1");
    trust.acknowledge_key_change("bob", "bob-d1").unwrap();
    trust
        .mark_verified("bob", "bob-d1", &kc.new_fingerprint_hex, 250)
        .unwrap();

    // Assert
    assert_eq!(kc.new_key_version, 2);
    assert!(matches!(
        blocked,
        Err(E2eeError::KeyChangeUnacknowledged { .. })
    ));
    assert_eq!(
        trust.get_peer("bob", "bob-d1").unwrap().trust_status,
        PeerIdentityTrustStatus::Verified
    );
}

#[test]
fn e2ee_group_sender_keys_kick_rotation_and_sframe_media_anti_replay() {
    // Arrange
    let mut alice_grp = GroupSenderKeyStore::new();
    let mut bob_grp = GroupSenderKeyStore::new();
    let mut charlie_grp = GroupSenderKeyStore::new();
    let dist_v1 = alice_grp
        .create_own_sender_key("grp-team", "alice", "alice-d1")
        .unwrap();
    let wire_v1 = dist_v1.to_bytes().unwrap();
    bob_grp
        .import_distribution(&SenderKeyDistribution::from_bytes(&wire_v1).unwrap())
        .unwrap();
    charlie_grp.import_distribution(&dist_v1).unwrap();

    // Act — Charlie kicked -> rotate Sender Key & SFrame epoch (1 -> 2)
    let dist_v2 = alice_grp
        .rotate_on_membership_change("grp-team", "alice", "alice-d1", Some("charlie"))
        .unwrap();
    let sf_alice = alice_grp
        .derive_own_sframe_key("grp-team", "sfu-room-1", 42)
        .unwrap();
    let sf_bob = derive_sframe_key_material(
        &dist_v2.chain_key().unwrap(),
        "sfu-room-1",
        dist_v2.sframe_epoch,
        42,
    )
    .unwrap();
    bob_grp.import_distribution(&dist_v2).unwrap();

    let msg = alice_grp
        .encrypt_group_message("grp-team", b"ke-hoach-moi")
        .unwrap();
    let bob_msg = bob_grp.decrypt_group_message("grp-team", "alice", &msg);
    let charlie_msg = charlie_grp.decrypt_group_message("grp-team", "alice", &msg);

    let mut enc = SframeEncryptor::new(sf_alice);
    let mut dec = SframeDecryptor::new();
    dec.set_key(sf_bob);
    let pkt = enc.encrypt_frame(b"opus-frame-secret").unwrap();
    let hdr = parse_sframe_header(&pkt).unwrap();
    let opened = dec.decrypt_frame(&pkt).unwrap();
    let replay = dec.decrypt_frame(&pkt);

    // Assert
    assert!(
        matches!(bob_msg, MessageDecryptOutcome::Decrypted(p) if p.expose() == b"ke-hoach-moi")
    );
    assert!(matches!(
        charlie_msg,
        MessageDecryptOutcome::Desync(d) if d.rekey_needed && d.reason == DesyncReason::SenderKeyMissing
    ));
    assert_eq!((hdr.key_id, hdr.counter), (42, 0));
    assert_eq!(opened.expose().as_slice(), b"opus-frame-secret");
    assert!(matches!(replay, Err(E2eeError::ReplayDetected { .. })));
}

#[tokio::test]
async fn ios_nse_spool_ingests_idempotently_via_single_writer_and_indexes_fts5() {
    // Arrange — private sandbox SQLite (Main App) & separate App Group spool dir (NSE)
    let sandbox_dir = TempDir::new().unwrap();
    let spool_dir = TempDir::new().unwrap();
    let factory = DbConnectionFactory::new(DbConfig::new(
        sandbox_dir.path().join("chat_main.db"),
        DeviceMemoryProfile::Mobile,
    ));
    let writer =
        SqliteWriterHandle::spawn(factory.open_writer().unwrap(), WriteBatchConfig::default())
            .unwrap();
    let reader = SqliteReadOnlyPool::open(&factory, 2).unwrap();
    writer
        .upsert_conversation(ConversationRow {
            id: "conv-nse-1".to_owned(),
            conv_type: "DIRECT".to_owned(),
            title: Some("Bob".to_owned()),
            avatar_media_id: None,
            my_role: "MEMBER".to_owned(),
            current_epoch: 1,
            server_head_seq: 0,
            last_read_seq_id: 0,
            unread_count: 0,
            muted_until_ms: None,
            last_message_preview: None,
            last_message_at_ms: None,
            updated_at_ms: 1_000,
        })
        .await
        .unwrap();

    let spool_key = SecretKey32::random().unwrap();
    let m1 = build_spool_entry(101, 10_000, "Đồng bộ dữ liệu E2EE qua iOS NSE");
    let m2 = build_spool_entry(102, 11_000, "Tin nhắn thứ hai không chạm WAL");
    seal_ios_nse_spool_file(spool_dir.path(), &spool_key, &m2).unwrap();
    seal_ios_nse_spool_file(spool_dir.path(), &spool_key, &m1).unwrap();
    seal_ios_nse_spool_file(spool_dir.path(), &spool_key, &m1).unwrap();

    // Act — Main App Single-Writer merges spool files idempotently & deletes spool files
    let r1 = ingest_ios_nse_spool_into_writer(spool_dir.path(), &spool_key, &writer)
        .await
        .unwrap();
    let r2 = ingest_ios_nse_spool_into_writer(spool_dir.path(), &spool_key, &writer)
        .await
        .unwrap();
    let hits = reader
        .search_messages_fts("dong bo", Some("conv-nse-1".to_owned()), 10, 0)
        .await
        .unwrap();
    let remaining: Vec<_> = std::fs::read_dir(spool_dir.path()).unwrap().collect();
    writer.shutdown().await.unwrap();

    // Assert
    assert_eq!(
        (
            r1.files_scanned,
            r1.messages_ingested,
            r1.duplicates_skipped,
            r1.files_deleted
        ),
        (3, 2, 1, 3)
    );
    assert_eq!(r2.files_scanned, 0);
    assert!(remaining.is_empty());
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].server_msg_id.as_deref(), Some("srv-101"));
}
