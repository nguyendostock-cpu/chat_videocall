//! User profile (`GET`/`PATCH /api/v1/users/me`) & block-aware username search (`GET /api/v1/users/search`) (`WP-02`, `US-005`).

mod domain;
mod handlers;
mod repo;
mod types;

pub use domain::build_like_search_pattern;
pub use handlers::{UsersState, get_me, router, search_users, update_me};
pub use repo::{PgUsersRepository, UsersRepository};
pub use types::{
    SearchUsersQuery, SearchUsersResponse, UpdateProfileRequest, UserProfileDto, UserSearchItemDto,
};

#[cfg(test)]
mod tests;
