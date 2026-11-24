//! Error code mapping, Zero-PII `Debug` redaction, and uninitialized-runtime guard tests.

use tempfile::TempDir;

use crate::transport::{CoreErrorCode as TransportCode, TransportError};

use super::super::conversations::list_conversations;
use super::super::dto::{ClientPlatform, CoreEvent};
use super::super::dto_auth::{LoginInput, RegisterInput, UserProfileDto};
use super::super::dto_calls::{IceCandidateDto, IceServerDto, SfuJoinInfoDto};
use super::super::dto_chat::{FtsSearchHitDto, MessageDto, MessageTypeDto};
use super::super::error::{CoreError, CoreErrorCode};
use super::super::system::shutdown_core_sdk;
use super::fixtures::{runtime_test_lock, sample_config};

#[test]
fn core_error_code_all_17_variants_round_trip_with_transport() {
    // Arrange
    let codes = CoreErrorCode::ALL;

    // Act & Assert
    assert_eq!(codes.len(), 17);
    for code in codes {
        let transport_code = code.to_transport();
        assert_eq!(CoreErrorCode::from_transport(transport_code), code);
        assert_eq!(code.is_retryable(), transport_code.is_retryable());
        assert_eq!(code.user_hint_key(), transport_code.user_hint_key());
        assert!(!code.user_hint_key().is_empty());
    }

    let err = TransportError::new(TransportCode::RateLimited, "slow down")
        .with_retry_after_ms(Some(5_000));
    let mapped = CoreError::from(err);
    assert_eq!(mapped.code, CoreErrorCode::RateLimited);
    assert!(mapped.is_retryable);
    assert_eq!(mapped.retry_after_ms, Some(5_000));
    assert_eq!(mapped.user_hint_key, "error.common.rate_limited");
}

#[test]
fn zero_pii_debug_redacts_auth_and_config_secrets() {
    // Arrange
    let dir = TempDir::new().expect("tempdir");
    let cfg = sample_config(&dir, ClientPlatform::Android);
    let reg = RegisterInput {
        username: "alice".to_owned(),
        email: "alice@secret.example".to_owned(),
        password: "SuperSecretPassword!123".to_owned(),
        display_name: "Alice".to_owned(),
        invite_code: None,
    };
    let login = LoginInput {
        identifier: "alice@secret.example".to_owned(),
        password: "SuperSecretPassword!123".to_owned(),
    };
    let profile = UserProfileDto {
        id: "u1".to_owned(),
        username: "alice".to_owned(),
        display_name: "Alice".to_owned(),
        email: Some("alice@secret.example".to_owned()),
        avatar_media_id: None,
    };
    let secret_evt = CoreEvent::SecretStoreSaveRequested {
        refresh_token: Some("raw-refresh-token-xyz".to_owned()),
    };

    // Act
    let out = format!("{cfg:?} {reg:?} {login:?} {profile:?} {secret_evt:?}");

    // Assert
    for leaked in [
        "aaaaaaaaaaaaaaaa",
        "alice@secret.example",
        "SuperSecretPassword!123",
        "raw-refresh-token-xyz",
    ] {
        assert!(!out.contains(leaked), "PII leaked: {leaked}");
    }
    assert!(out.contains("[REDACTED]"));
}

#[test]
fn zero_pii_debug_redacts_messages_fts_and_call_signaling() {
    // Arrange
    let msg = MessageDto {
        local_rowid: 1,
        server_msg_id: None,
        client_msg_id: Some("c1".to_owned()),
        conversation_id: "conv1".to_owned(),
        sender_id: "u1".to_owned(),
        msg_type: MessageTypeDto::Text,
        timeline_epoch: 1,
        seq_id: None,
        seq_sub_order: 0,
        body_text: Some("TopSecretMessageBody".to_owned()),
        media_id: None,
        media: None,
        reply_to_msg_id: None,
        send_status: "SENDING".to_owned(),
        created_at_ms: 1000,
        edited_at_ms: None,
        revoked_at_ms: None,
        system_event: None,
        marker_kind: None,
    };
    let hit = FtsSearchHitDto {
        local_rowid: 1,
        conversation_id: "conv1".to_owned(),
        snippet: "<b>TopSecretSnippet</b>".to_owned(),
        created_at_ms: 1000,
        server_msg_id: None,
        sender_id: None,
    };
    let ice_srv = IceServerDto {
        urls: vec!["turns:turn.example:443".to_owned()],
        username: Some("123:u1".to_owned()),
        credential: Some("hmac-secret-cred".to_owned()),
    };
    let cand = IceCandidateDto {
        candidate: "candidate:1 1 UDP 2122252543 192.168.1.42 54321 typ host".to_owned(),
        sdp_mid: "0".to_owned(),
        sdp_mline_index: 0,
    };
    let sfu = sample_sfu_join_info();

    // Act
    let out = format!("{msg:?} {hit:?} {ice_srv:?} {cand:?} {sfu:?}");

    // Assert
    for leaked in [
        "TopSecretMessageBody",
        "TopSecretSnippet",
        "hmac-secret-cred",
        "192.168.1.42",
        "eyJ.secret.jwt",
    ] {
        assert!(!out.contains(leaked), "PII leaked: {leaked}");
    }
    assert!(out.contains("[REDACTED]"));
}

fn sample_sfu_join_info() -> SfuJoinInfoDto {
    SfuJoinInfoDto {
        call_id: "c1".to_owned(),
        room_id: "r1".to_owned(),
        sfu_endpoint: "wss://sfu.example".to_owned(),
        call_join_token: "eyJ.secret.jwt".to_owned(),
        expires_in_secs: 300,
        participant_user_ids: vec!["u1".to_owned(), "u2".to_owned(), "u3".to_owned()],
        can_publish: true,
        can_screen_share: true,
        sframe_required: false,
    }
}

#[tokio::test]
async fn uninitialized_runtime_returns_typed_error_without_panicking() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let _ = shutdown_core_sdk().await;

    // Act
    let err = list_conversations(20, None)
        .await
        .expect_err("must fail before init");

    // Assert
    assert_eq!(err.code, CoreErrorCode::ServiceUnavailable);
    assert!(!err.is_retryable);
}
