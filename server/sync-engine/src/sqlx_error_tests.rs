use chat_common::error::{AppError, ErrorCode};

use super::map_sqlx_error;

#[test]
fn map_sqlx_error_maps_pool_timed_out_and_pool_closed_to_503_service_unavailable() {
    // Arrange & Act
    let timed_out = map_sqlx_error(sqlx::Error::PoolTimedOut);
    let closed = map_sqlx_error(sqlx::Error::PoolClosed);

    // Assert
    assert!(matches!(
        timed_out,
        AppError::ExternalUnavailable {
            service: "postgresql"
        }
    ));
    assert_eq!(timed_out.error_code(), ErrorCode::ServiceUnavailable);
    assert_eq!(timed_out.http_status().as_u16(), 503);
    assert!(timed_out.error_code().is_retryable());

    assert!(matches!(
        closed,
        AppError::ExternalUnavailable {
            service: "postgresql"
        }
    ));
    assert_eq!(closed.error_code(), ErrorCode::ServiceUnavailable);
    assert_eq!(closed.http_status().as_u16(), 503);
}

#[test]
fn map_sqlx_error_maps_other_database_errors_to_storage_500() {
    // Arrange & Act
    let err = map_sqlx_error(sqlx::Error::RowNotFound);

    // Assert
    assert!(matches!(err, AppError::Storage(_)));
    assert_eq!(err.error_code(), ErrorCode::Internal);
    assert_eq!(err.http_status().as_u16(), 500);
}
