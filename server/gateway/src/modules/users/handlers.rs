//! HTTP handlers and router for `/api/v1/users/me` & `/api/v1/users/search` (`US-005`).

use std::sync::Arc;

use axum::extract::{FromRef, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use sqlx::PgPool;

use chat_common::error::AppError;

use crate::middleware::auth_jwt::{AuthJwtState, AuthPrincipal, HttpError, RequestId};
use crate::middleware::rate_limit::{RateLimitBucket, RateLimitState};

use super::domain::build_like_search_pattern;
use super::repo::{PgUsersRepository, UsersRepository};
use super::types::{
    SearchUsersQuery, SearchUsersResponse, UpdateProfileRequest, ValidatedProfileUpdate,
    ValidatedSearchQuery,
};

/// Shared state for `/api/v1/users/*` routes owned by `WP-02`.
#[derive(Debug, Clone)]
pub struct UsersState {
    pub repo: Arc<dyn UsersRepository>,
    pub rate_limiter: Arc<RateLimitState>,
}

impl UsersState {
    /// Creates production [`UsersState`] backed by `PostgreSQL`.
    #[must_use]
    pub fn from_pg(pool: PgPool, rate_limiter: Arc<RateLimitState>) -> Self {
        Self {
            repo: Arc::new(PgUsersRepository::new(pool)),
            rate_limiter,
        }
    }
}

/// `GET /api/v1/users/me`
pub async fn get_me(
    State(state): State<UsersState>,
    principal: AuthPrincipal,
    req_id: RequestId,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let profile = state
        .repo
        .get_me(principal.user_id)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0))?;

    Ok((StatusCode::OK, Json(profile)))
}

/// `PATCH /api/v1/users/me`
pub async fn update_me(
    State(state): State<UsersState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Json(body): Json<UpdateProfileRequest>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::GeneralUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let patch = ValidatedProfileUpdate::parse(body)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let updated = state
        .repo
        .update_me(
            principal.user_id,
            patch.display_name.as_deref(),
            patch.avatar_media_id,
        )
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?
        .ok_or_else(|| HttpError::with_request_id(AppError::NotFound, req_id.0))?;

    Ok((StatusCode::OK, Json(updated)))
}

/// `GET /api/v1/users/search?username=<q>&limit=20`
pub async fn search_users(
    State(state): State<UsersState>,
    principal: AuthPrincipal,
    req_id: RequestId,
    Query(query): Query<SearchUsersQuery>,
) -> Result<impl IntoResponse, HttpError> {
    state
        .rate_limiter
        .check_user(RateLimitBucket::UserSearchUser, principal.user_id)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;

    let validated = ValidatedSearchQuery::parse(&query)
        .map_err(|err| HttpError::with_request_id(err, req_id.0.clone()))?;
    let pattern = build_like_search_pattern(&validated.username);

    let users = state
        .repo
        .search_users(principal.user_id, &pattern, validated.limit)
        .await
        .map_err(|err| HttpError::with_request_id(err, req_id.0))?;

    Ok((StatusCode::OK, Json(SearchUsersResponse { users })))
}

/// Mounts `/api/v1/users/me` and `/api/v1/users/search`.
pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    UsersState: FromRef<S>,
    AuthJwtState: FromRef<S>,
{
    Router::new()
        .route("/api/v1/users/me", get(get_me).patch(update_me))
        .route("/api/v1/users/search", get(search_users))
}
