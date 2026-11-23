//! Unit tests for `modules::users` LIKE search escaping, anonymization, and block-filtered search.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use chrono::{TimeZone, Utc};
use serde_json::Value;
use tower::ServiceExt as _;
use uuid::Uuid;

use super::super::{
    build_anonymized_identity, build_like_search_pattern, select_group_successor,
    verify_argon2_password_sync,
};
use super::fixtures::build_search_harness;

#[test]
fn like_pattern_escapes_sql_wildcards() {
    // Arrange & Act
    let pattern = build_like_search_pattern("Alice_100%\\x");

    // Assert
    assert_eq!(pattern, "%alice\\_100\\%\\\\x%");
}

#[test]
fn anonymized_identity_satisfies_username_constraint_and_successor_priority() {
    // Arrange
    let uid = Uuid::now_v7();
    let t0 = Utc.with_ymd_and_hms(2026, 11, 23, 0, 0, 0).unwrap();
    let owner = Uuid::now_v7();
    let old_member = Uuid::now_v7();
    let old_admin = Uuid::now_v7();
    let new_admin = Uuid::now_v7();

    // Act
    let (uname, email) = build_anonymized_identity(uid);
    let chosen_admin = select_group_successor(
        owner,
        &[
            (owner, "OWNER", t0),
            (old_member, "MEMBER", t0 + chrono::Duration::seconds(1)),
            (new_admin, "ADMIN", t0 + chrono::Duration::seconds(30)),
            (old_admin, "ADMIN", t0 + chrono::Duration::seconds(10)),
        ],
    );
    let chosen_member = select_group_successor(
        owner,
        &[
            (owner, "OWNER", t0),
            (new_admin, "MEMBER", t0 + chrono::Duration::seconds(20)),
            (old_member, "MEMBER", t0 + chrono::Duration::seconds(5)),
        ],
    );

    // Assert
    assert_eq!(uname.len(), 32);
    assert!(uname.starts_with("del_"));
    assert!(
        uname
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    );
    assert!(email.ends_with("@deleted.invalid"));
    assert_eq!(chosen_admin, Some(old_admin));
    assert_eq!(chosen_member, Some(old_member));
    assert!(verify_argon2_password_sync("pw", "!DELETED!").is_err());
}

#[tokio::test]
async fn search_users_hides_blocked_users_and_omits_emails() {
    // Arrange
    let (app, token) = build_search_harness().await;

    // Act
    let req = Request::builder()
        .uri("/api/v1/users/search?username=bob")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();

    // Assert
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 16 * 1024)
        .await
        .unwrap();
    let body_str = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(!body_str.contains("bob@example.com"));
    let json: Value = serde_json::from_str(&body_str).unwrap();
    let arr = json["users"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["username"], "bob_dev");
}
