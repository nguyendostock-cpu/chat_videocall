//! User profile (`GET`/`PATCH`/`DELETE /api/v1/users/me`) & block-aware username search
//! (`GET /api/v1/users/search`) (`WP-02`, `WP-14`, `US-005`, `US-006`).

mod domain;
mod handlers;
mod repo;
mod types;

pub use domain::{
    build_anonymized_identity, build_like_search_pattern, select_group_successor,
    verify_argon2_password_sync,
};
pub use handlers::{
    AccountDeletionDeps, UsersState, delete_my_account, get_me, router, search_users, update_me,
};
pub use repo::{PgUsersRepository, UsersRepository};
pub use types::{
    DeleteAccountOutcome, DeleteAccountParams, DeleteAccountRequest, RevokedUserDevice,
    SearchUsersQuery, SearchUsersResponse, UpdateProfileRequest, UserProfileDto, UserSearchItemDto,
};

#[cfg(test)]
mod tests;
