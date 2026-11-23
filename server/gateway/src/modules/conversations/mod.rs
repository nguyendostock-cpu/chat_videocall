//! Direct/Group conversation CRUD, anti-IDOR guards, RBAC (`OWNER`/`ADMIN`/`MEMBER`),
//! atomic `OWNER` transfer, and `SYSTEM_GROUP` `ConversationEvent` sequencing (`WP-06`, `US-004`).

mod domain;
mod handlers;
mod repo;
mod types;

pub use handlers::{
    ConversationSfuKickHook, ConversationsState, add_members, create_conversation,
    get_conversation, list_conversations, remove_member, router, update_conversation,
    update_member_role,
};
pub use repo::{
    ConversationsRepository, InMemoryConversationsRepository, PgConversationsRepository,
};
pub use types::{
    AddMembersRequest, ConversationDetailDto, ConversationSummaryDto, ConversationTypeDto,
    CreateConversationOutcome, CreateConversationRequest, EmittedSystemEvent,
    ListConversationsQuery, ListConversationsResponse, MAX_ADD_MEMBERS_BATCH, MAX_GROUP_MEMBERS,
    MAX_GROUP_TITLE_CHARS, MemberItemDto, MemberRoleDto, MutateConversationOutcome,
    RemoveMemberQuery, UpdateConversationRequest, UpdateMemberRoleRequest,
};

#[cfg(test)]
mod tests;
