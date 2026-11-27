//! Comprehensive unit & `SQLite` tests for `preview.rs` and `preview_backfill.rs` (`Sub-Wave 5.1A`,
//! `message-preview-architecture.md` §7.1).

use tempfile::tempdir;

use crate::storage::{
    ConversationRow, DbConfig, DbConnectionFactory, DeviceMemoryProfile,
    KEY_PREVIEW_FORMAT_VERSION, LocalStorage, MediaCacheRow, NewMessageRecord, UserCacheRecord,
    encode_candidate_preview, heal_legacy_previews_if_needed, recompute_conversation_preview_in_tx,
    select_latest_preview_candidate,
};

use super::{
    MAX_PREVIEW_CHARS, PREVIEW_SENTINEL, PreviewInput, classify_media_kind, encode_message_preview,
    heal_orphan_legacy_preview, looks_like_raw_uuid, sanitize_single_line,
};

struct CallCase {
    media: &'static str,
    outcome: &'static str,
    sender: &'static str,
    current: Option<&'static str>,
    dur: u64,
    expected_suffix: &'static str,
}

const CALL_CASES: [CallCase; 13] = [
    CallCase {
        media: "audio",
        outcome: "completed",
        sender: "u-me",
        current: Some("u-me"),
        dur: 125,
        expected_suffix: "call|audio|completed|out|125",
    },
    CallCase {
        media: "audio",
        outcome: "completed",
        sender: "u-peer",
        current: Some("u-me"),
        dur: 0,
        expected_suffix: "call|audio|completed|in|0",
    },
    CallCase {
        media: "video",
        outcome: "completed",
        sender: "u-peer",
        current: Some("u-me"),
        dur: 90,
        expected_suffix: "call|video|completed|in|90",
    },
    CallCase {
        media: "video",
        outcome: "completed",
        sender: "u-me",
        current: None,
        dur: 42,
        expected_suffix: "call|video|completed|unk|42",
    },
    CallCase {
        media: "audio",
        outcome: "missed",
        sender: "u-peer",
        current: Some("u-me"),
        dur: 30,
        expected_suffix: "call|audio|missed|in|0",
    },
    CallCase {
        media: "video",
        outcome: "missed",
        sender: "u-peer",
        current: Some("u-me"),
        dur: 10,
        expected_suffix: "call|video|missed|in|0",
    },
    CallCase {
        media: "audio",
        outcome: "missed",
        sender: "u-me",
        current: Some("u-me"),
        dur: 0,
        expected_suffix: "call|audio|missed|out|0",
    },
    CallCase {
        media: "video",
        outcome: "missed",
        sender: "u-me",
        current: Some("u-me"),
        dur: 0,
        expected_suffix: "call|video|missed|out|0",
    },
    CallCase {
        media: "audio",
        outcome: "canceled",
        sender: "u-me",
        current: Some("u-me"),
        dur: 5,
        expected_suffix: "call|audio|canceled|out|0",
    },
    CallCase {
        media: "video",
        outcome: "cancelled",
        sender: "u-peer",
        current: Some("u-me"),
        dur: 5,
        expected_suffix: "call|video|canceled|in|0",
    },
    CallCase {
        media: "audio",
        outcome: "rejected",
        sender: "u-peer",
        current: Some("u-me"),
        dur: 0,
        expected_suffix: "call|audio|rejected|in|0",
    },
    CallCase {
        media: "video",
        outcome: "declined",
        sender: "u-me",
        current: Some("u-me"),
        dur: 0,
        expected_suffix: "call|video|rejected|out|0",
    },
    CallCase {
        media: "unknown",
        outcome: "weird",
        sender: "u-peer",
        current: Some("u-me"),
        dur: 99,
        expected_suffix: "call|unk|unk|in|0",
    },
];

#[test]
fn call_event_matrix_encodes_media_outcome_direction_and_duration() {
    for c in CALL_CASES {
        let json = format!(
            r#"{{"call_id":"01a21557-d7ec-7481-9b69-afb907b25a94","media_kind":"{}","outcome":"{}","duration_secs":{}}}"#,
            c.media, c.outcome, c.dur
        );
        let encoded = encode_message_preview(&PreviewInput {
            msg_type: "CALL_EVENT",
            body_text: Some(&json),
            metadata_json: Some("{}"),
            sender_id: Some(c.sender),
            current_user_id: c.current,
            ..PreviewInput::default()
        });
        assert_eq!(
            encoded.as_deref(),
            Some(format!("{PREVIEW_SENTINEL}{}", c.expected_suffix).as_str())
        );
    }
}

#[test]
fn orphan_legacy_mumuplayer_truncated_120_char_json_infers_completed_when_duration_positive() {
    let truncated_audio = r#"{"call_id":"01a21557-d7ec-7481-9b69-afb907b25a94","duration_secs":45,"ended_at_ms":1774500000000,"media_kind":"audio","o…"#;
    assert_eq!(
        heal_orphan_legacy_preview(truncated_audio).as_deref(),
        Some("\u{001F}p1|call|audio|completed|unk|45")
    );

    let truncated_video_zero = r#"{"call_id":"01a21557-d7ec-7481-9b69-afb907b25a94","duration_secs":0,"ended_at_ms":1774500000000,"media_kind":"video","ou…"#;
    assert_eq!(
        heal_orphan_legacy_preview(truncated_video_zero).as_deref(),
        Some("\u{001F}p1|call|video|unk|unk|0")
    );

    let full_missed = r#"{"call_id":"01a21557-d7ec-7481-9b69-afb907b25a94","duration_secs":0,"media_kind":"video","outcome":"missed"}"#;
    assert_eq!(
        heal_orphan_legacy_preview(full_missed).as_deref(),
        Some("\u{001F}p1|call|video|missed|unk|0")
    );

    assert_eq!(
        heal_orphan_legacy_preview("[Cuộc gọi]").as_deref(),
        Some("\u{001F}p1|call|unk|unk|unk|0")
    );
    assert_eq!(
        heal_orphan_legacy_preview("[Tệp đính kèm]").as_deref(),
        Some("\u{001F}p1|media|file|")
    );
    assert_eq!(
        heal_orphan_legacy_preview("[Thông báo nhóm]").as_deref(),
        Some("\u{001F}p1|sys|other|")
    );
    assert_eq!(
        heal_orphan_legacy_preview("Tin nhắn đã bị thu hồi").as_deref(),
        Some("\u{001F}p1|revoked")
    );
    assert_eq!(heal_orphan_legacy_preview("Xin chào bình thường"), None);
    assert_eq!(heal_orphan_legacy_preview("\u{001F}p1|revoked"), None);
}

#[test]
fn orphan_legacy_call_json_heals_short_truncated_long_call_id_quotes_spaces_and_outcome_prefix() {
    let short_under_68 = r#"{"call_id":"01a21557-d7ec-7481-9b69-afb907b25a94","duration…"#;
    assert!(short_under_68.chars().count() < 68);
    assert_eq!(
        heal_orphan_legacy_preview(short_under_68).as_deref(),
        Some("\u{001F}p1|call|unk|unk|unk|0")
    );

    let long_call_id_128 = format!(r#"{{"call_id":"{}…"#, "a".repeat(118));
    assert_eq!(
        heal_orphan_legacy_preview(&long_call_id_128).as_deref(),
        Some("\u{001F}p1|call|unk|unk|unk|0")
    );

    let single_quoted = "{'call_id':'01a21557-d7ec-7481-9b69-afb907b25a94','media_kind':'vid…";
    assert_eq!(
        heal_orphan_legacy_preview(single_quoted).as_deref(),
        Some("\u{001F}p1|call|video|unk|unk|0")
    );
    assert_eq!(
        heal_orphan_legacy_preview("{'call_id':'abc'…").as_deref(),
        Some("\u{001F}p1|call|unk|unk|unk|0")
    );

    let spaced =
        r#"{ "call_id" : "c-1", "duration_secs" : 30, "media_kind" : "audio", "outcome" : "compl…"#;
    assert_eq!(
        heal_orphan_legacy_preview(spaced).as_deref(),
        Some("\u{001F}p1|call|audio|completed|unk|30")
    );

    let missed_prefix =
        r#"{"call_id":"c-2","duration_secs":0,"media_kind":"audio","outcome":"misse…"#;
    assert_eq!(
        heal_orphan_legacy_preview(missed_prefix).as_deref(),
        Some("\u{001F}p1|call|audio|missed|unk|0")
    );
    let canceled_dots =
        r#"{"call_id":"c-3","duration_secs":0,"media_kind":"video","outcome":"cance..."#;
    assert_eq!(
        heal_orphan_legacy_preview(canceled_dots).as_deref(),
        Some("\u{001F}p1|call|video|canceled|unk|0")
    );
    let declined_prefix =
        r#"{"call_id":"c-4","duration_secs":0,"media_kind":"audio","outcome":"decli…"#;
    assert_eq!(
        heal_orphan_legacy_preview(declined_prefix).as_deref(),
        Some("\u{001F}p1|call|audio|rejected|unk|0")
    );

    assert_eq!(heal_orphan_legacy_preview(r#"{"other":"val"…"#), None);
    assert_eq!(heal_orphan_legacy_preview("{'other':'val'…"), None);
}

#[test]
fn anti_spoofing_and_bidi_sanitization_blocks_control_separators_and_rtl_overrides() {
    let user_json_text = r#"{"call_id":"01a21557-d7ec-7481-9b69-afb907b25a94","outcome":"missed"}"#;
    let encoded_json_text = encode_message_preview(&PreviewInput {
        msg_type: "TEXT",
        body_text: Some(user_json_text),
        ..PreviewInput::default()
    });
    assert_eq!(encoded_json_text.as_deref(), Some(user_json_text));
    assert!(
        !encoded_json_text
            .unwrap_or_default()
            .starts_with('\u{001F}')
    );

    let spoofed = "\u{001F}p1|call|video|missed|in|0";
    let encoded_spoof = encode_message_preview(&PreviewInput {
        msg_type: "TEXT",
        body_text: Some(spoofed),
        ..PreviewInput::default()
    })
    .expect("sanitized");
    assert_eq!(encoded_spoof, "p1|call|video|missed|in|0");
    assert!(!encoded_spoof.contains('\u{001F}'));

    let bidi_and_sep = "report_\u{202E}fdp.exe\u{2028}line2\u{2029}\u{2066}iso\u{2069}\u{061C}alm\u{200E}lrm\u{200F}rlm\t  ok";
    let cleaned = sanitize_single_line(bidi_and_sep, MAX_PREVIEW_CHARS);
    assert_eq!(cleaned, "report_ fdp.exe line2 iso alm lrm rlm ok");

    let long_text = "a".repeat(125);
    let truncated = sanitize_single_line(&long_text, MAX_PREVIEW_CHARS);
    assert_eq!(truncated.chars().count(), MAX_PREVIEW_CHARS + 1);
    assert!(truncated.ends_with('…'));
}

#[test]
fn media_and_system_group_encode_clean_tails_and_block_raw_uuids() {
    assert_eq!(classify_media_kind(Some("image/webp"), None), "image");
    assert_eq!(classify_media_kind(Some("video/mp4"), None), "video");
    assert_eq!(classify_media_kind(Some("audio/ogg"), None), "audio");
    assert_eq!(
        classify_media_kind(Some("application/octet-stream"), Some("clip.MOV")),
        "video"
    );
    assert_eq!(classify_media_kind(None, Some("doc.pdf")), "file");
    assert!(looks_like_raw_uuid("01a21557-d7ec-7481-9b69-afb907b25a94"));
    assert!(!looks_like_raw_uuid("quarterly-report.pdf"));

    let uuid_file = r#"{"media":{"media_id":"m1","file_name":"01a21557-d7ec-7481-9b69-afb907b25a94","mime_type":"application/pdf"}}"#;
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "MEDIA",
            metadata_json: Some(uuid_file),
            ..PreviewInput::default()
        })
        .as_deref(),
        Some("\u{001F}p1|media|file|")
    );
    let img_meta = r#"{"media":{"media_id":"m2","file_name":"pic.png","mime_type":"image/png"}}"#;
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "MEDIA",
            body_text: Some("A | B | C"),
            metadata_json: Some(img_meta),
            ..PreviewInput::default()
        })
        .as_deref(),
        Some("\u{001F}p1|media|image|A | B | C")
    );

    let sys_added = r#"{"system_event":{"event_kind":"MEMBER_ADDED","target_user_id":"01a21557-d7ec-7481-9b69-afb907b25a94"}}"#;
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "SYSTEM_GROUP",
            metadata_json: Some(sys_added),
            target_display_name: Some("Lan Anh"),
            ..PreviewInput::default()
        })
        .as_deref(),
        Some("\u{001F}p1|sys|member_added|Lan Anh")
    );
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "SYSTEM_GROUP",
            metadata_json: Some(sys_added),
            target_display_name: Some("01a21557-d7ec-7481-9b69-afb907b25a94"),
            ..PreviewInput::default()
        })
        .as_deref(),
        Some("\u{001F}p1|sys|member_added|")
    );
}

#[test]
fn revoked_markers_e2ee_and_empty_text_follow_9_step_priority_order() {
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "CALL_EVENT",
            body_text: Some(r#"{"call_id":"1","media_kind":"audio","outcome":"missed"}"#),
            revoked: true,
            ..PreviewInput::default()
        })
        .as_deref(),
        Some("\u{001F}p1|revoked")
    );
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "SYSTEM_SYNC_GAP",
            ..PreviewInput::default()
        })
        .as_deref(),
        Some("\u{001F}p1|marker|sync_gap")
    );
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "SYSTEM_EPOCH_RESET",
            ..PreviewInput::default()
        })
        .as_deref(),
        Some("\u{001F}p1|marker|epoch_reset")
    );
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "TEXT",
            metadata_json: Some(r#"{"e2ee":true,"e2ee_desync":true}"#),
            ..PreviewInput::default()
        })
        .as_deref(),
        Some("\u{001F}p1|e2ee|desync")
    );
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "TEXT",
            metadata_json: Some(r#"{"e2ee":true}"#),
            ..PreviewInput::default()
        })
        .as_deref(),
        Some("\u{001F}p1|e2ee|encrypted")
    );
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "TEXT",
            body_text: Some("   "),
            ..PreviewInput::default()
        }),
        None
    );
}

#[test]
fn plaintext_body_takes_precedence_over_stale_e2ee_desync_flag() {
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "TEXT",
            body_text: Some("recovered plaintext"),
            metadata_json: Some(r#"{"e2ee":true,"e2ee_desync":true}"#),
            ..PreviewInput::default()
        })
        .as_deref(),
        Some("recovered plaintext")
    );
    assert_eq!(
        encode_message_preview(&PreviewInput {
            msg_type: "MEDIA",
            metadata_json: Some(
                r#"{"e2ee":true,"e2ee_desync":true,"media":{"media_id":"m1","file_name":"encrypted.bin","mime_type":"application/octet-stream"}}"#
            ),
            ..PreviewInput::default()
        })
        .as_deref(),
        Some("\u{001F}p1|e2ee|desync")
    );
}

async fn seed_three_tier_rooms(storage: &LocalStorage) {
    for cid in ["r-perm", "r-send", "r-retry-old", "r-marker"] {
        let conv = sample_conv(cid, None);
        storage
            .writer()
            .upsert_conversation(conv)
            .await
            .expect("conv");
    }
    let seeds = [
        ("r-perm", Some(10), "committed 10", "SENT", 2_000),
        ("r-perm", None, "blocked", "FAILED_NO_PERMISSION", 5_000),
        ("r-send", Some(10), "committed 10", "SENT", 2_000),
        ("r-send", None, "sending now", "SENDING", 5_000),
        ("r-retry-old", Some(10), "committed 10", "SENT", 4_000),
        (
            "r-retry-old",
            None,
            "stale retry",
            "FAILED_RETRYABLE",
            1_500,
        ),
    ];
    for (cid, seq, body, status, ts) in seeds {
        let row = sample_msg(cid, seq, "TEXT", Some(body), status, ts);
        storage.writer().insert_message(row).await.expect("ins");
    }
    let mut marker = sample_msg("r-marker", Some(49), "SYSTEM_SYNC_GAP", None, "SENT", 3_000);
    marker.seq_sub_order = 1;
    storage
        .writer()
        .insert_timeline_marker(marker)
        .await
        .expect("marker");
}

async fn read_encoded_candidate(storage: &LocalStorage, conv_id: &str) -> Option<String> {
    let cid = conv_id.to_owned();
    let cand = storage
        .reader()
        .execute(move |conn| select_latest_preview_candidate(conn, &cid))
        .await
        .expect("q")?;
    encode_candidate_preview(&cand, None)
}

#[tokio::test]
async fn three_tier_precedence_filters_permanent_failed_and_prefers_newer_sending() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("preview_3tier.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    let storage = factory.open_storage().expect("open");
    seed_three_tier_rooms(&storage).await;

    assert_eq!(
        read_encoded_candidate(&storage, "r-perm").await.as_deref(),
        Some("committed 10")
    );
    assert_eq!(
        read_encoded_candidate(&storage, "r-send").await.as_deref(),
        Some("sending now")
    );
    assert_eq!(
        read_encoded_candidate(&storage, "r-retry-old")
            .await
            .as_deref(),
        Some("committed 10")
    );
    assert_eq!(
        read_encoded_candidate(&storage, "r-marker")
            .await
            .as_deref(),
        Some("\u{001F}p1|marker|sync_gap")
    );
    storage.writer().shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn tier_a_permanent_failed_alone_clears_preview_to_none() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("preview_perm_only.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    let storage = factory.open_storage().expect("open");

    storage
        .writer()
        .upsert_conversation(sample_conv("r-perm-only", Some("optimistic leaked")))
        .await
        .expect("conv");
    storage
        .writer()
        .insert_message(sample_msg(
            "r-perm-only",
            None,
            "TEXT",
            Some("blocked first msg"),
            "FAILED_NO_PERMISSION",
            4_000,
        ))
        .await
        .expect("ins");
    assert_eq!(read_encoded_candidate(&storage, "r-perm-only").await, None);
    let refreshed = storage
        .writer()
        .refresh_conversation_preview("r-perm-only", None)
        .await
        .expect("refresh");
    assert_eq!(refreshed, None);
    assert_eq!(read_conv_preview(&storage, "r-perm-only").await, None);
    storage.writer().shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn tier_a_permanent_failed_does_not_shadow_older_sending_message() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("preview_perm_shadow.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    let storage = factory.open_storage().expect("open");

    storage
        .writer()
        .upsert_conversation(sample_conv("r-perm-shadow", None))
        .await
        .expect("conv");
    for row in [
        sample_msg(
            "r-perm-shadow",
            Some(10),
            "TEXT",
            Some("committed B1"),
            "SENT",
            1_000,
        ),
        sample_msg(
            "r-perm-shadow",
            None,
            "TEXT",
            Some("sending A1"),
            "SENDING",
            2_000,
        ),
        sample_msg(
            "r-perm-shadow",
            None,
            "TEXT",
            Some("too large A2"),
            "FAILED_PAYLOAD_TOO_LARGE",
            3_000,
        ),
    ] {
        storage.writer().insert_message(row).await.expect("ins");
    }
    assert_eq!(
        read_encoded_candidate(&storage, "r-perm-shadow")
            .await
            .as_deref(),
        Some("sending A1")
    );
    storage.writer().shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn tier_a_vs_tier_b_tie_breaks_deterministically_by_local_rowid() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("preview_tie_break.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    let storage = factory.open_storage().expect("open");

    for cid in ["r-tie-b-newer", "r-tie-a-newer"] {
        storage
            .writer()
            .upsert_conversation(sample_conv(cid, None))
            .await
            .expect("conv");
    }
    for row in [
        sample_msg(
            "r-tie-b-newer",
            None,
            "TEXT",
            Some("pending first"),
            "SENDING",
            5_000,
        ),
        sample_msg(
            "r-tie-b-newer",
            Some(1),
            "TEXT",
            Some("committed later"),
            "SENT",
            5_000,
        ),
        sample_msg(
            "r-tie-a-newer",
            Some(1),
            "TEXT",
            Some("committed first"),
            "SENT",
            5_000,
        ),
        sample_msg(
            "r-tie-a-newer",
            None,
            "TEXT",
            Some("pending later"),
            "SENDING",
            5_000,
        ),
    ] {
        storage.writer().insert_message(row).await.expect("ins");
    }
    assert_eq!(
        read_encoded_candidate(&storage, "r-tie-b-newer")
            .await
            .as_deref(),
        Some("committed later")
    );
    assert_eq!(
        read_encoded_candidate(&storage, "r-tie-a-newer")
            .await
            .as_deref(),
        Some("pending later")
    );
    storage.writer().shutdown().await.expect("shutdown");
}

async fn seed_self_heal_rooms(storage: &LocalStorage) {
    let dirty_orphan = r#"{"call_id":"01a21557-d7ec-7481-9b69-afb907b25a94","duration_secs":45,"ended_at_ms":1774500000000,"media_kind":"audio","o…"#;
    for (cid, preview) in [
        ("r-orphan", Some(dirty_orphan)),
        ("r-media", Some("[Tệp đính kèm]")),
        ("r-sys", Some("[Thông báo nhóm]")),
        ("r-empty", Some("stale preview")),
    ] {
        storage
            .writer()
            .upsert_conversation(sample_conv(cid, preview))
            .await
            .expect("conv");
    }
    storage
        .writer()
        .upsert_media_cache(MediaCacheRow {
            media_id: "mid-1".to_owned(),
            conversation_id: Some("r-media".to_owned()),
            file_name: "invoice.pdf".to_owned(),
            mime_type: "application/pdf".to_owned(),
            size_bytes: 1024,
            download_status: "NOT_DOWNLOADED".to_owned(),
            last_accessed_at_ms: 1_000,
            ..MediaCacheRow::default()
        })
        .await
        .expect("media cache");
    let mut media_msg = sample_msg("r-media", Some(1), "MEDIA", None, "SENT", 2_000);
    media_msg.media_id = Some("mid-1".to_owned());
    storage
        .writer()
        .insert_message(media_msg)
        .await
        .expect("media msg");

    storage
        .writer()
        .upsert_user_cache(UserCacheRecord {
            id: "u-target".to_owned(),
            username: "minh".to_owned(),
            display_name: "Minh Tran".to_owned(),
            avatar_media_id: None,
            is_blocked: false,
            updated_at_ms: 1_000,
        })
        .await
        .expect("user cache");
    let mut sys_msg = sample_msg("r-sys", Some(1), "SYSTEM_GROUP", None, "SENT", 2_000);
    sys_msg.metadata_json =
        r#"{"system_event":{"event_kind":"MEMBER_ADDED","target_user_id":"u-target"}}"#.to_owned();
    storage
        .writer()
        .insert_message(sys_msg)
        .await
        .expect("sys msg");
}

async fn read_conv_preview(storage: &LocalStorage, conv_id: &str) -> Option<String> {
    storage
        .reader()
        .get_conversation(conv_id)
        .await
        .expect("q")
        .expect("row")
        .last_message_preview
}

#[tokio::test]
async fn cold_start_self_heal_is_idempotent_enriches_caches_and_clears_empty_room_on_recompute() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("preview_heal.db");
    let factory = DbConnectionFactory::new(DbConfig::new(&db_path, DeviceMemoryProfile::Desktop));
    let storage = factory.open_storage().expect("open");
    seed_self_heal_rooms(&storage).await;

    let first = storage
        .writer()
        .heal_legacy_conversation_previews(Some("u-me".to_owned()))
        .await
        .expect("heal 1");
    let second = storage
        .writer()
        .heal_legacy_conversation_previews(Some("u-me".to_owned()))
        .await
        .expect("heal 2");
    assert_eq!((first, second), (3, 0));
    let ver = storage
        .reader()
        .get_local_meta(KEY_PREVIEW_FORMAT_VERSION)
        .await
        .expect("meta");
    assert_eq!(ver.as_deref(), Some("1"));
    assert_eq!(
        read_conv_preview(&storage, "r-orphan").await.as_deref(),
        Some("\u{001F}p1|call|audio|completed|unk|45")
    );
    assert_eq!(
        read_conv_preview(&storage, "r-media").await.as_deref(),
        Some("\u{001F}p1|media|file|invoice.pdf")
    );
    assert_eq!(
        read_conv_preview(&storage, "r-sys").await.as_deref(),
        Some("\u{001F}p1|sys|member_added|Minh Tran")
    );

    let recomputed = storage
        .writer()
        .refresh_conversation_preview("r-empty", None)
        .await
        .expect("refresh empty");
    assert_eq!(recomputed, None);
    assert_eq!(read_conv_preview(&storage, "r-empty").await, None);
    storage.writer().shutdown().await.expect("shutdown");

    let mut raw_conn = factory.open_writer().expect("raw conn");
    assert_eq!(
        heal_legacy_previews_if_needed(&mut raw_conn, None).expect("noop"),
        0
    );
    let tx = raw_conn.transaction().expect("tx");
    assert_eq!(
        recompute_conversation_preview_in_tx(&tx, "r-empty", None).expect("tx"),
        None
    );
    tx.commit().expect("commit");
}

fn sample_conv(id: &str, preview: Option<&str>) -> ConversationRow {
    ConversationRow {
        id: id.to_owned(),
        conv_type: "DIRECT".to_owned(),
        title: Some(id.to_owned()),
        avatar_media_id: None,
        my_role: "MEMBER".to_owned(),
        current_epoch: 1,
        server_head_seq: 10,
        last_read_seq_id: 0,
        unread_count: 0,
        muted_until_ms: None,
        last_message_preview: preview.map(ToOwned::to_owned),
        last_message_at_ms: Some(1_000),
        updated_at_ms: 1_000,
    }
}

fn sample_msg(
    conv_id: &str,
    seq_id: Option<i64>,
    msg_type: &str,
    body_text: Option<&str>,
    send_status: &str,
    created_at_ms: i64,
) -> NewMessageRecord {
    NewMessageRecord {
        server_msg_id: seq_id.map(|s| format!("srv-{conv_id}-{s}")),
        client_msg_id: format!("cli-{conv_id}-{created_at_ms}-{send_status}"),
        conversation_id: conv_id.to_owned(),
        timeline_epoch: 1,
        seq_id,
        seq_sub_order: 0,
        sender_id: "u-peer".to_owned(),
        msg_type: msg_type.to_owned(),
        body_text: body_text.map(ToOwned::to_owned),
        media_id: None,
        reply_to_msg_id: None,
        metadata_json: "{}".to_owned(),
        send_status: send_status.to_owned(),
        edited_at_ms: None,
        revoked_at_ms: None,
        created_at_ms,
    }
}
