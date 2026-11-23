//! Offline stub error guarantees and input validation negative-space tests for FRB APIs.

use tempfile::TempDir;

use super::super::auth::{
    auth_change_password, auth_forgot_password, auth_login, auth_register, auth_reset_password,
    delete_account, revoke_device,
};
use super::super::calls::{
    call_answer, call_hangup, call_reject, call_send_ice_candidate, call_send_ice_restart,
    call_start_1to1, call_update_media_state, call_upgrade_to_sfu, get_ice_servers,
    sfu_send_control, sfu_update_viewport,
};
use super::super::contacts::{
    block_user, create_invite, redeem_invite, report_abuse, unblock_user,
};
use super::super::conversations::{
    add_conversation_members, create_conversation, get_conversation_details, remove_member,
    update_conversation, update_member_role,
};
use super::super::dto::ClientPlatform;
use super::super::dto_auth::{
    AbuseReportInput, CreateInviteInput, InviteTypeDto, LoginInput, RegisterInput,
};
use super::super::dto_calls::{CallMediaKindDto, CallMediaStateDto, IceCandidateDto};
use super::super::dto_chat::{CreateConversationInput, MemberRoleDto};
use super::super::error::CoreErrorCode;
use super::super::media::{download_media_file, send_media_file};
use super::super::system::{init_core_sdk, set_mobile_secret_tokens, shutdown_core_sdk};
use super::fixtures::{runtime_test_lock, sample_config};

#[tokio::test]
async fn phase2_call_stubs_and_mobile_hydration_return_expected_results() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    init_core_sdk(sample_config(&temp, ClientPlatform::Ios))
        .await
        .expect("init ios");
    set_mobile_secret_tokens(Some("refresh-token-initial".to_owned())).expect("hydrate");
    set_mobile_secret_tokens(None).expect("clear");

    // Act: without active WS or reachable HTTP server, Phase 2 APIs return ServiceUnavailable
    let codes = [
        get_ice_servers().await.expect_err("ice").code,
        call_start_1to1("c1".to_owned(), CallMediaKindDto::Video, "v=0".to_owned())
            .await
            .expect_err("start")
            .code,
        call_answer("call1".to_owned(), "v=0".to_owned())
            .await
            .expect_err("answer")
            .code,
        call_reject("call1".to_owned(), "DECLINED".to_owned())
            .await
            .expect_err("reject")
            .code,
        call_hangup("call1".to_owned(), "NORMAL".to_owned())
            .await
            .expect_err("hangup")
            .code,
        call_send_ice_candidate(
            "call1".to_owned(),
            IceCandidateDto {
                candidate: "cand".to_owned(),
                sdp_mid: "0".to_owned(),
                sdp_mline_index: 0,
            },
        )
        .await
        .expect_err("cand")
        .code,
        call_send_ice_restart("call1".to_owned(), "v=0".to_owned(), false)
            .await
            .expect_err("restart")
            .code,
        call_update_media_state(
            "call1".to_owned(),
            CallMediaStateDto {
                mic_muted: false,
                camera_enabled: true,
                screen_share_active: false,
                audio_first_fallback_active: false,
            },
        )
        .await
        .expect_err("state")
        .code,
    ];

    // Assert
    assert!(
        codes
            .iter()
            .all(|c| *c == CoreErrorCode::ServiceUnavailable)
    );
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn phase3_sfu_and_safety_stubs_return_typed_errors() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    init_core_sdk(sample_config(&temp, ClientPlatform::Android))
        .await
        .expect("init android");

    // Act: SFU + Phase 2 safety APIs return ServiceUnavailable offline without active WS/session
    let codes = [
        call_upgrade_to_sfu("call1".to_owned(), vec!["u3".to_owned()])
            .await
            .expect_err("upgrade")
            .code,
        sfu_send_control("r1".to_owned(), "JOIN".to_owned(), "{}".to_owned())
            .await
            .expect_err("ctrl")
            .code,
        sfu_update_viewport("r1".to_owned(), vec![], false)
            .await
            .expect_err("viewport")
            .code,
        delete_account("pw".to_owned())
            .await
            .expect_err("delete")
            .code,
        report_abuse(AbuseReportInput {
            target_user_id: Some("u2".to_owned()),
            conversation_id: None,
            message_id: None,
            reason_code: "SPAM".to_owned(),
            details: None,
        })
        .await
        .expect_err("report")
        .code,
    ];

    // Assert
    assert!(
        codes
            .iter()
            .all(|c| *c == CoreErrorCode::ServiceUnavailable)
    );
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn auth_and_contacts_validation_rejects_empty_inputs() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    let mut bad_cfg = sample_config(&temp, ClientPlatform::Linux);
    bad_cfg.db_dir_path = " ".to_owned();

    // Act
    let init_err = init_core_sdk(bad_cfg).await.expect_err("bad cfg");
    init_core_sdk(sample_config(&temp, ClientPlatform::Linux))
        .await
        .expect("init");
    let codes = [
        init_err.code,
        auth_register(RegisterInput {
            username: String::new(),
            email: "a@b.c".to_owned(),
            password: "pw".to_owned(),
            display_name: "A".to_owned(),
            invite_code: None,
        })
        .await
        .expect_err("reg")
        .code,
        auth_login(LoginInput {
            identifier: String::new(),
            password: "pw".to_owned(),
        })
        .await
        .expect_err("login")
        .code,
        auth_change_password(String::new(), "new".to_owned())
            .await
            .expect_err("cpw")
            .code,
        auth_forgot_password(" ".to_owned())
            .await
            .expect_err("fpw")
            .code,
        auth_reset_password(String::new(), "new".to_owned())
            .await
            .expect_err("rpw")
            .code,
        revoke_device(String::new()).await.expect_err("dev").code,
        block_user(String::new()).await.expect_err("blk").code,
        unblock_user(String::new()).await.expect_err("unblk").code,
        create_invite(CreateInviteInput {
            invite_type: InviteTypeDto::DirectContact,
            conversation_id: None,
            max_uses: None,
            expires_in_hours: 0,
        })
        .await
        .expect_err("inv")
        .code,
        redeem_invite(String::new()).await.expect_err("redeem").code,
    ];

    // Assert
    assert!(codes.iter().all(|c| *c == CoreErrorCode::InvalidInput));
    shutdown_core_sdk().await.expect("shutdown");
}

#[tokio::test]
async fn conversations_and_media_validation_rejects_empty_inputs() {
    // Arrange
    let _guard = runtime_test_lock().lock().await;
    let temp = TempDir::new().expect("tempdir");
    init_core_sdk(sample_config(&temp, ClientPlatform::Macos))
        .await
        .expect("init");

    // Act
    let codes = [
        create_conversation(CreateConversationInput {
            is_group: false,
            title: None,
            member_user_ids: vec![],
        })
        .await
        .expect_err("create")
        .code,
        get_conversation_details(String::new())
            .await
            .expect_err("details")
            .code,
        update_conversation(String::new(), None, None)
            .await
            .expect_err("update")
            .code,
        add_conversation_members("c1".to_owned(), vec![])
            .await
            .expect_err("add")
            .code,
        update_member_role(String::new(), "u1".to_owned(), MemberRoleDto::Admin)
            .await
            .expect_err("role")
            .code,
        remove_member(String::new(), "u1".to_owned(), None)
            .await
            .expect_err("remove")
            .code,
        send_media_file(String::new(), "a.png".to_owned(), None)
            .await
            .expect_err("send_media")
            .code,
        download_media_file(String::new())
            .await
            .expect_err("dl_media")
            .code,
    ];

    // Assert
    assert!(codes.iter().all(|c| *c == CoreErrorCode::InvalidInput));
    shutdown_core_sdk().await.expect("shutdown");
}
