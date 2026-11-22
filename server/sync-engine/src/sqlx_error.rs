//! Unified `sqlx::Error` -> [`AppError`] mapping (`MED-G3-02`).

use chat_common::error::AppError;

/// Maps a [`sqlx::Error`] into an [`AppError`], translating pool exhaustion/shutdown
/// (`PoolTimedOut`, `PoolClosed`) into `503 SERVICE_UNAVAILABLE` so clients retry with backoff.
#[must_use]
pub fn map_sqlx_error(err: sqlx::Error) -> AppError {
    match err {
        sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed => AppError::ExternalUnavailable {
            service: "postgresql",
        },
        other => AppError::Storage(Box::new(other)),
    }
}

#[cfg(test)]
#[path = "sqlx_error_tests.rs"]
mod tests;
