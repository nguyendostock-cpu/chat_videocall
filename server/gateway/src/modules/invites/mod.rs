//! Direct contact & group invite creation/redemption module (`WP-02`, `US-005`).

mod domain;
mod handlers;
mod repo;
mod types;

pub use domain::canonical_direct_pair_key;
pub use handlers::{InvitesState, create_invite, redeem_invite, router};
pub use repo::{InvitesRepository, PgInvitesRepository, consume_signup_invite_in_tx};
pub use types::{
    CreateInviteRequest, CreateInviteResponse, InviteType, RedeemInviteResponse, RedeemOutcome,
};

#[cfg(test)]
mod tests;
