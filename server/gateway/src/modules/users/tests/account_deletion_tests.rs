//! Unit tests for `DELETE /api/v1/users/me` password check, anonymization, and revocation.

use std::collections::HashSet;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use tower::ServiceExt as _;

use chat_sync_engine::broker::{BrokerEvent, BrokerSubscription, BrokerTopic, MessageBroker as _};

use crate::audit::AuditAction;

use super::fixtures::{DeleteHarness, build_delete_harness, delete_me_req};

#[tokio::test]
async fn delete_my_account_rejects_wrong_password_and_anonymizes_on_valid_password() {
    // Arrange
    let h = build_delete_harness().await;
    let mut sub = h
        .broker
        .subscribe(BrokerTopic::SessionRevocations)
        .await
        .unwrap();

    // Act 1: wrong password -> 401
    let bad_res = h
        .app
        .clone()
        .oneshot(delete_me_req(&h.token, "wrong-password-123"))
        .await
        .unwrap();
    assert_eq!(bad_res.status(), StatusCode::UNAUTHORIZED);

    // Act 2: empty password -> 400
    let empty_res = h
        .app
        .clone()
        .oneshot(delete_me_req(&h.token, ""))
        .await
        .unwrap();
    assert_eq!(empty_res.status(), StatusCode::BAD_REQUEST);

    // Act 3: valid password -> 204
    let ok_res = h
        .app
        .clone()
        .oneshot(delete_me_req(&h.token, "correct-horse-battery"))
        .await
        .unwrap();
    assert_eq!(ok_res.status(), StatusCode::NO_CONTENT);

    // Assert
    assert_revocations_and_broker(&h, &mut sub).await;
    assert_store_and_audit_anonymized(&h).await;
}

async fn assert_revocations_and_broker(h: &DeleteHarness, sub: &mut BrokerSubscription) {
    assert!(h.jwt.is_revoked(h.device_1, 1));
    assert!(h.jwt.is_revoked(h.device_2, 3));
    let follow_up = Request::builder()
        .uri("/api/v1/users/me")
        .header(header::AUTHORIZATION, format!("Bearer {}", h.token))
        .body(Body::empty())
        .unwrap();
    let blocked_res = h.app.clone().oneshot(follow_up).await.unwrap();
    assert_eq!(blocked_res.status(), StatusCode::UNAUTHORIZED);

    let mut seen_devices = HashSet::new();
    for _ in 0..2 {
        let msg = sub.recv().await.unwrap();
        if let BrokerEvent::SessionRevoked(sig) = msg.event {
            assert_eq!(sig.user_id, h.alice_id);
            assert_eq!(sig.reason, "ACCOUNT_DELETED");
            seen_devices.insert(sig.device_id);
        }
    }
    assert!(seen_devices.contains(&h.device_1));
    assert!(seen_devices.contains(&h.device_2));
}

async fn assert_store_and_audit_anonymized(h: &DeleteHarness) {
    let store = h.repo.store.lock().await;
    assert!(store.deleted_users.contains(&h.alice_id));
    let u = store.users.iter().find(|u| u.id == h.alice_id).unwrap();
    assert!(u.username.starts_with("del_"));
    assert!(u.email.ends_with("@deleted.invalid"));
    let all_push_cleared = store.devices[&h.alice_id].iter().all(|d| !d.2);
    assert!(all_push_cleared);

    let g1 = &store.groups[&h.group_admin_first];
    assert!(
        g1.members
            .iter()
            .any(|m| m.0 == h.admin_successor && m.1 == "OWNER")
    );
    assert!(!g1.members.iter().any(|m| m.0 == h.alice_id));

    let g2 = &store.groups[&h.group_member_only];
    assert!(
        g2.members
            .iter()
            .any(|m| m.0 == h.member_successor && m.1 == "OWNER")
    );

    let audits = h.audit_sink.snapshot();
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].action, AuditAction::AccountDeleted);
    let meta = audits[0].metadata.to_string();
    assert!(!meta.contains("alice_del@example.com"));
    assert!(!meta.contains("correct-horse-battery"));
}
