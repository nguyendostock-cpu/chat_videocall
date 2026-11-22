use std::io;

use http::StatusCode;

use super::{AppError, ErrorCode};

#[test]
fn all_17_error_codes_roundtrip_with_proto_and_have_hint_keys() {
    // Arrange & Act & Assert
    assert_eq!(ErrorCode::ALL.len(), 17);
    for (idx, code) in ErrorCode::ALL.iter().copied().enumerate() {
        let wire = code.to_proto();
        assert_eq!(wire as usize, idx + 1);
        assert_eq!(ErrorCode::from_proto(wire), code);
        assert!(!code.as_str().is_empty());
        assert!(!code.user_hint_key().is_empty());
    }
}

#[test]
fn app_error_never_leaks_internal_storage_details_to_client() {
    // Arrange
    let err = AppError::Storage(Box::new(io::Error::other(
        "SELECT password_hash FROM users WHERE email = 'secret@example.com'",
    )));

    // Act
    let resp = err.to_error_response("req-123");
    let frame = err.to_proto_error_frame();

    // Assert
    assert_eq!(err.http_status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(resp.error_code, ErrorCode::Internal);
    assert!(!resp.message.contains("SELECT"));
    assert!(!resp.message.contains("secret@example.com"));
    assert!(!frame.message.contains("SELECT"));
    assert!(frame.is_retryable);
}

#[test]
fn rate_limited_maps_status_429_and_retry_after() {
    // Arrange
    let err = AppError::RateLimited {
        retry_after_secs: 12,
    };

    // Act
    let resp = err.to_error_response("req-429");
    let frame = err.to_proto_error_frame();

    // Assert
    assert_eq!(err.http_status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(resp.retry_after_secs, Some(12));
    assert_eq!(frame.retry_after_ms, 12_000);
    assert!(frame.is_retryable);
}

#[test]
fn media_expired_and_session_revoked_map_expected_statuses() {
    // Arrange
    let media = AppError::MediaExpired;
    let revoked = AppError::Auth {
        code: ErrorCode::SessionRevoked,
    };

    // Act & Assert
    assert_eq!(media.http_status(), StatusCode::GONE);
    assert_eq!(media.error_code().as_str(), "MEDIA_EXPIRED");
    assert_eq!(revoked.http_status(), StatusCode::UNAUTHORIZED);
    assert_eq!(revoked.error_code().as_str(), "SESSION_REVOKED");
}
