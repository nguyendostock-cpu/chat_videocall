//! User blocking foundation module (`GET/POST/DELETE /api/v1/users/blocks`, `G1-D3`, `WP-06`)
//! and bidirectional [`UserBlockChecker`] for 1-1 direct messaging flows.

mod domain;
mod handlers;
mod repo;
mod types;

pub use handlers::{BlocksState, block_user, list_blocks, router, unblock_user};
pub use repo::{
    BlocksRepository, InMemoryBlocksRepository, PgBlocksRepository, SQL_CHECK_ACTIVE_TARGET_USER,
    SQL_DELETE_USER_BLOCK, SQL_IS_BLOCKED_EITHER_WAY, SQL_LIST_BLOCKED_USERS,
    SQL_UPSERT_USER_BLOCK, UserBlockChecker, assert_direct_message_allowed,
    is_blocked_between_in_tx, is_blocked_between_pg,
};
pub use types::{
    BlockUserRequest, BlockUserResponse, BlockedUserDto, InMemoryBlockUser,
    ListBlockedUsersResponse,
};

#[cfg(test)]
mod tests;
