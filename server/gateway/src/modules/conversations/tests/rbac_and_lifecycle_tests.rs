//! Unit tests for direct pair deduplication, group RBAC, owner transfer, send checks, and SFU kick hooks.

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use chrono::{TimeZone, Utc};
use serde_json::json;
use uuid::Uuid;

use chat_common::clock::{Clock as _, FixedClock};
use chat_common::error::{AppError, ErrorCode};
use chat_common::security::Ed25519JwtCodec;
use chat_sync_engine::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _};

use crate::middleware::auth_jwt::AuthJwtState;
use crate::middleware::rate_limit::RateLimitState;
use crate::ws::session::MokaSessionRevocationCache;

use super::super::{
    ConversationSfuKickHook, ConversationsRepository as _, ConversationsState,
    InMemoryConversationsRepository, router,
};
use super::fixtures::{
    RecordingSfuKickHook, TestResult, TestState, build_harness, find_member_role, issue_token,
    send_delete_member, send_json, setup_test_group,
};

#[tokio::test]
async fn direct_conversation_deduplicates_pair_key_and_rejects_bidirectional_block_with_403()
-> TestResult {
    // Arrange
    let harness = build_harness()?;
    let (alice, bob, blocked) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    harness.repo.register_user(alice, "alice", "Alice").await;
    harness.repo.register_user(bob, "bob", "Bob").await;
    harness
        .repo
        .register_user(blocked, "blocked", "Blocked")
        .await;
    harness.repo.add_block(blocked, alice).await;
    let alice_jwt = issue_token(&harness.jwt, &harness.clock, alice)?;
    let bob_jwt = issue_token(&harness.jwt, &harness.clock, bob)?;

    // Act
    let (st1, body1) = send_json(
        &harness.app,
        Method::POST,
        "/api/v1/conversations",
        &alice_jwt,
        Some(json!({ "conv_type": "DIRECT", "member_user_ids": [bob] })),
    )
    .await?;
    let (st2, body2) = send_json(
        &harness.app,
        Method::POST,
        "/api/v1/conversations",
        &bob_jwt,
        Some(json!({ "conv_type": "DIRECT", "member_user_ids": [alice] })),
    )
    .await?;
    let (st3, body3) = send_json(
        &harness.app,
        Method::POST,
        "/api/v1/conversations",
        &alice_jwt,
        Some(json!({ "conv_type": "DIRECT", "member_user_ids": [blocked] })),
    )
    .await?;

    // Assert
    assert_eq!(st1, StatusCode::CREATED);
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(body1["id"], body2["id"]);
    assert_eq!(st3, StatusCode::FORBIDDEN);
    assert_eq!(body3["error_code"], ErrorCode::Forbidden.as_str());
    Ok(())
}

#[tokio::test]
async fn group_rbac_enforces_anti_idor_and_atomic_owner_transfer_with_system_events() -> TestResult
{
    // Arrange
    let harness = build_harness()?;
    let (owner, member_a, outsider) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    harness
        .repo
        .register_user(outsider, "outsider", "Outsider")
        .await;
    let (conv_id, owner_jwt) = setup_test_group(&harness, owner, member_a).await?;
    let member_a_jwt = issue_token(&harness.jwt, &harness.clock, member_a)?;
    let outsider_jwt = issue_token(&harness.jwt, &harness.clock, outsider)?;
    let mut conv_sub = harness
        .broker
        .subscribe(BrokerTopic::Conversation(conv_id))
        .await?;

    // Act
    let (idor_st, _) = send_json(
        &harness.app,
        Method::GET,
        &format!("/api/v1/conversations/{conv_id}"),
        &outsider_jwt,
        None,
    )
    .await?;
    let (member_patch_st, _) = send_json(
        &harness.app,
        Method::PATCH,
        &format!("/api/v1/conversations/{conv_id}"),
        &member_a_jwt,
        Some(json!({ "title": "Hijacked" })),
    )
    .await?;
    let (transfer_st, transfer_json) = send_json(
        &harness.app,
        Method::PATCH,
        &format!("/api/v1/conversations/{conv_id}/members/{member_a}"),
        &owner_jwt,
        Some(json!({ "role": "OWNER" })),
    )
    .await?;
    let broker_msg = conv_sub
        .recv()
        .await
        .map_err(|e| format!("broker recv failed: {e:?}"))?;
    let sys_msgs = harness.repo.system_messages(conv_id).await;

    // Assert
    assert_eq!(idor_st, StatusCode::FORBIDDEN);
    assert_eq!(member_patch_st, StatusCode::FORBIDDEN);
    assert_eq!(transfer_st, StatusCode::OK);
    assert_eq!(find_member_role(&transfer_json, owner), Some("ADMIN"));
    assert_eq!(find_member_role(&transfer_json, member_a), Some("OWNER"));
    assert!(matches!(
        broker_msg.event,
        BrokerEvent::ConversationUpdated(_)
    ));
    assert_eq!(sys_msgs.len(), 2);
    assert!(
        sys_msgs
            .iter()
            .all(|m| m.seq_id >= 1 && m.system_event.is_some())
    );
    Ok(())
}

#[tokio::test]
async fn owner_self_leave_requires_successor_when_other_members_remain() -> TestResult {
    // Arrange
    let harness = build_harness()?;
    let (owner, member_a, member_b) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    harness
        .repo
        .register_user(member_b, "member_b", "Member B")
        .await;
    let (conv_id, owner_jwt) = setup_test_group(&harness, owner, member_a).await?;
    let member_b_jwt = issue_token(&harness.jwt, &harness.clock, member_b)?;

    // Act
    let (add_st, _) = send_json(
        &harness.app,
        Method::POST,
        &format!("/api/v1/conversations/{conv_id}/members"),
        &owner_jwt,
        Some(json!({ "user_ids": [member_b] })),
    )
    .await?;
    let (conflict_st, conflict_json) = send_json(
        &harness.app,
        Method::DELETE,
        &format!("/api/v1/conversations/{conv_id}/members/{owner}"),
        &owner_jwt,
        None,
    )
    .await?;
    let (leave_ok_st, _) = send_json(
        &harness.app,
        Method::DELETE,
        &format!("/api/v1/conversations/{conv_id}/members/{owner}?successor_user_id={member_b}"),
        &owner_jwt,
        None,
    )
    .await?;
    let (detail_st, detail_json) = send_json(
        &harness.app,
        Method::GET,
        &format!("/api/v1/conversations/{conv_id}"),
        &member_b_jwt,
        None,
    )
    .await?;

    // Assert
    assert_eq!(add_st, StatusCode::OK);
    assert_eq!(conflict_st, StatusCode::CONFLICT);
    assert_eq!(conflict_json["error_code"], ErrorCode::Conflict.as_str());
    assert_eq!(leave_ok_st, StatusCode::NO_CONTENT);
    assert_eq!(detail_st, StatusCode::OK);
    assert_eq!(find_member_role(&detail_json, member_b), Some("OWNER"));
    Ok(())
}

#[tokio::test]
async fn send_permission_and_member_ids_enforce_membership_and_direct_blocks() -> TestResult {
    // Arrange
    let harness = build_harness()?;
    let (alice, bob, outsider) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    harness.repo.register_user(alice, "alice", "Alice").await;
    harness.repo.register_user(bob, "bob", "Bob").await;
    harness
        .repo
        .register_user(outsider, "outsider", "Outsider")
        .await;
    let dm = harness
        .repo
        .create_direct(alice, bob, harness.clock.now_utc())
        .await?;
    let conv_id = dm.conversation.id;

    // Act & Assert: member allowed, outsider forbidden, bidirectional block forbidden
    harness.repo.check_send_permission(alice, conv_id).await?;
    assert!(matches!(
        harness.repo.check_send_permission(outsider, conv_id).await,
        Err(AppError::Forbidden)
    ));
    let ids = harness.repo.list_member_ids(alice, conv_id).await?;
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&alice) && ids.contains(&bob));
    assert!(matches!(
        harness.repo.list_member_ids(outsider, conv_id).await,
        Err(AppError::Forbidden)
    ));

    harness.repo.add_block(bob, alice).await;
    assert!(matches!(
        harness.repo.check_send_permission(alice, conv_id).await,
        Err(AppError::Forbidden)
    ));
    Ok(())
}

#[tokio::test]
async fn remove_member_triggers_sfu_kick_hook_only_on_authorized_removal() -> TestResult {
    // Arrange
    let repo = Arc::new(InMemoryConversationsRepository::new());
    let broker = Arc::new(InProcessBroker::new(16));
    let clock = Arc::new(FixedClock::new(
        Utc.with_ymd_and_hms(2026, 11, 23, 12, 0, 0).unwrap(),
    ));
    let clock_dyn = Arc::clone(&clock) as Arc<dyn chat_common::clock::Clock>;
    let jwt = AuthJwtState::new(
        Arc::new(Ed25519JwtCodec::from_seed([8_u8; 32], "iss", "aud")),
        Arc::new(MokaSessionRevocationCache::default()),
        Arc::clone(&clock_dyn),
    );
    let hook = Arc::new(RecordingSfuKickHook::default());
    let conversations = ConversationsState {
        repo: Arc::clone(&repo) as Arc<_>,
        rate_limiter: Arc::new(RateLimitState::new()),
        broker: Arc::clone(&broker) as Arc<_>,
        clock: Arc::clone(&clock_dyn),
        sfu_kick_hook: Some(Arc::clone(&hook) as Arc<dyn ConversationSfuKickHook>),
        detail_coalescer: Arc::new(chat_sync_engine::coalescer::SingleflightCoalescer::default()),
    };
    let app = router().with_state(TestState {
        conversations,
        jwt: jwt.clone(),
    });
    let (owner, member, outsider) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let conv_id = repo
        .create_group(owner, "SFU Group", &[member], clock.now_utc())
        .await?
        .conversation
        .id;
    let outsider_tok = issue_token(&jwt, &clock, outsider)?;
    let owner_tok = issue_token(&jwt, &clock, owner)?;

    // Act & Assert 1: unauthorized outsider cannot remove member or fire kick hook
    assert_eq!(
        send_delete_member(&app, conv_id, member, &outsider_tok)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(hook.calls.lock().await.is_empty());

    // Act & Assert 2: authorized owner removes member and fires kick hook in < 3s
    let started = std::time::Instant::now();
    let ok = send_delete_member(&app, conv_id, member, &owner_tok).await;
    assert_eq!(ok.status(), StatusCode::NO_CONTENT);
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert_eq!(*hook.calls.lock().await, vec![(conv_id, member)]);
    Ok(())
}

#[tokio::test]
async fn direct_conversation_resolves_peer_title_and_notifies_peer_on_create() -> TestResult {
    // Arrange
    let harness = build_harness()?;
    let (alice, bob) = (Uuid::now_v7(), Uuid::now_v7());
    harness.repo.register_user(alice, "alice", "Alice A").await;
    harness.repo.register_user(bob, "bob", "Bob B").await;
    let alice_jwt = issue_token(&harness.jwt, &harness.clock, alice)?;
    let bob_jwt = issue_token(&harness.jwt, &harness.clock, bob)?;
    let mut bob_sub = harness.broker.subscribe(BrokerTopic::User(bob)).await?;

    // Act
    let (create_st, create_json) = send_json(
        &harness.app,
        Method::POST,
        "/api/v1/conversations",
        &alice_jwt,
        Some(json!({ "conv_type": "DIRECT", "member_user_ids": [bob] })),
    )
    .await?;
    let conv_id = create_json["id"].as_str().ok_or("missing id")?.to_owned();
    let bob_evt = bob_sub
        .recv()
        .await
        .map_err(|e| format!("bob broker recv failed: {e:?}"))?;
    let (list_st, list_json) = send_json(
        &harness.app,
        Method::GET,
        "/api/v1/conversations",
        &bob_jwt,
        None,
    )
    .await?;
    let (detail_alice_st, detail_alice_json) = send_json(
        &harness.app,
        Method::GET,
        &format!("/api/v1/conversations/{conv_id}"),
        &alice_jwt,
        None,
    )
    .await?;
    let (detail_bob_st, detail_bob_json) = send_json(
        &harness.app,
        Method::GET,
        &format!("/api/v1/conversations/{conv_id}"),
        &bob_jwt,
        None,
    )
    .await?;

    // Assert
    assert_eq!(create_st, StatusCode::CREATED);
    assert_eq!(create_json["title"], "Bob B");
    assert!(matches!(
        bob_evt.event,
        BrokerEvent::ConversationUpdated(ref ev)
            if ev.conversation_id == conv_id && ev.event_kind == "CREATED"
    ));
    assert_eq!(list_st, StatusCode::OK);
    assert_eq!(list_json["conversations"][0]["id"], conv_id);
    assert_eq!(list_json["conversations"][0]["title"], "Alice A");
    assert_eq!(detail_alice_st, StatusCode::OK);
    assert_eq!(detail_alice_json["title"], "Bob B");
    assert_eq!(detail_bob_st, StatusCode::OK);
    assert_eq!(detail_bob_json["title"], "Alice A");
    Ok(())
}
