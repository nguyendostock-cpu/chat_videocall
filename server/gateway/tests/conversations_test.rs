//! Live PG18 integration tests for Conversations CRUD, Group RBAC, Anti-IDOR, Invites & Blocks
//! (`WP-09`, `US-004`, `US-005`, `G1-D3`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use serde_json::{Value, json};
use uuid::Uuid;

use common::{TestGateway, TestUser, spawn_test_gateway};

async fn create_conv(gw: &TestGateway, token: &str, body: Value) -> (u16, Value) {
    let resp = gw
        .http
        .post(format!("{}/api/v1/conversations", gw.base_url))
        .header("authorization", TestGateway::bearer(token))
        .json(&body)
        .send()
        .await
        .expect("POST /conversations");
    let status = resp.status().as_u16();
    let json_body: Value = resp.json().await.expect("parse conv response");
    (status, json_body)
}

async fn verify_invite_and_rbac_transfer(
    gw: &TestGateway,
    conv_id: &str,
    alice: &TestUser,
    bob: &TestUser,
    charlie: &TestUser,
) {
    let invite: Value = gw
        .http
        .post(format!("{}/api/v1/invites", gw.base_url))
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .json(&json!({
            "invite_type": "GROUP_JOIN",
            "conversation_id": conv_id,
            "max_uses": 5,
            "expires_in_hours": 24
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let code = invite["code"].as_str().unwrap();

    let redeem = gw
        .http
        .post(format!("{}/api/v1/invites/{code}/redeem", gw.base_url))
        .header("authorization", TestGateway::bearer(&charlie.access_token))
        .send()
        .await
        .unwrap();
    assert_eq!(redeem.status(), 200);

    let member_url = format!(
        "{}/api/v1/conversations/{conv_id}/members/{}",
        gw.base_url, alice.user_id
    );
    let no_succ = gw
        .http
        .delete(&member_url)
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .send()
        .await
        .unwrap();
    assert_eq!(no_succ.status(), 409);

    let with_succ = gw
        .http
        .delete(format!("{member_url}?successor_user_id={}", bob.user_id))
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .send()
        .await
        .unwrap();
    assert_eq!(with_succ.status(), 204);

    let promote = gw
        .http
        .patch(format!(
            "{}/api/v1/conversations/{conv_id}/members/{}",
            gw.base_url, charlie.user_id
        ))
        .header("authorization", TestGateway::bearer(&bob.access_token))
        .json(&json!({ "role": "ADMIN" }))
        .send()
        .await
        .unwrap();
    assert_eq!(promote.status(), 200);
}

#[tokio::test]
async fn group_rbac_invites_anti_idor_and_owner_transfer_live_pg() {
    // Arrange
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let alice = gw.register_user("grp_a").await;
    let bob = gw.register_user("grp_b").await;
    let charlie = gw.register_user("grp_c").await;

    // Act 1: Create GROUP, check anti-IDOR and rename RBAC
    let (st, group) = create_conv(
        &gw,
        &alice.access_token,
        json!({ "conv_type": "GROUP", "title": "Wave 3 Crew", "member_user_ids": [bob.user_id] }),
    )
    .await;
    assert_eq!(st, 201);
    let conv_id = group["id"].as_str().unwrap();

    let idor = gw
        .http
        .get(format!("{}/api/v1/conversations/{conv_id}", gw.base_url))
        .header("authorization", TestGateway::bearer(&charlie.access_token))
        .send()
        .await
        .unwrap();
    assert_eq!(idor.status(), 403);

    let bob_patch = gw
        .http
        .patch(format!("{}/api/v1/conversations/{conv_id}", gw.base_url))
        .header("authorization", TestGateway::bearer(&bob.access_token))
        .json(&json!({ "title": "Denied" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bob_patch.status(), 403);

    let alice_patch = gw
        .http
        .patch(format!("{}/api/v1/conversations/{conv_id}", gw.base_url))
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .json(&json!({ "title": "Wave 3 Renamed" }))
        .send()
        .await
        .unwrap();
    assert_eq!(alice_patch.status(), 200);

    // Act 2: Invite redemption + OWNER successor transfer + ADMIN promotion
    verify_invite_and_rbac_transfer(&gw, conv_id, &alice, &bob, &charlie).await;
    gw.shutdown().await;
}

async fn set_block(gw: &TestGateway, token: &str, target: Uuid, blocked: bool) {
    let resp = if blocked {
        gw.http
            .post(format!("{}/api/v1/users/blocks", gw.base_url))
            .header("authorization", TestGateway::bearer(token))
            .json(&json!({ "blocked_user_id": target }))
            .send()
            .await
            .unwrap()
    } else {
        gw.http
            .delete(format!("{}/api/v1/users/blocks/{target}", gw.base_url))
            .header("authorization", TestGateway::bearer(token))
            .send()
            .await
            .unwrap()
    };
    assert_eq!(resp.status().as_u16(), if blocked { 201 } else { 204 });
}

#[tokio::test]
async fn user_blocks_guard_direct_conversations_live_pg() {
    // Arrange
    let Some(gw) = spawn_test_gateway(false).await else {
        return;
    };
    let alice = gw.register_user("blk_a").await;
    let bob = gw.register_user("blk_b").await;

    // Act 1: Block Bob -> list blocks -> DM creation returns 403
    set_block(&gw, &alice.access_token, bob.user_id, true).await;
    let list_json: Value = gw
        .http
        .get(format!("{}/api/v1/users/blocks", gw.base_url))
        .header("authorization", TestGateway::bearer(&alice.access_token))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_json["blocked_users"].as_array().unwrap().len(), 1);

    let (blocked_st, _) = create_conv(
        &gw,
        &bob.access_token,
        json!({ "conv_type": "DIRECT", "member_user_ids": [alice.user_id] }),
    )
    .await;
    assert_eq!(blocked_st, 403);

    // Act 2: Unblock Bob -> DM succeeds (201) and repeat reuses same ID (200)
    set_block(&gw, &alice.access_token, bob.user_id, false).await;
    let (st1, dm1) = create_conv(
        &gw,
        &bob.access_token,
        json!({ "conv_type": "DIRECT", "member_user_ids": [alice.user_id] }),
    )
    .await;
    let (st2, dm2) = create_conv(
        &gw,
        &alice.access_token,
        json!({ "conv_type": "DIRECT", "member_user_ids": [bob.user_id] }),
    )
    .await;
    assert_eq!(st1, 201);
    assert_eq!(st2, 200);
    assert_eq!(dm1["id"], dm2["id"]);

    gw.shutdown().await;
}
