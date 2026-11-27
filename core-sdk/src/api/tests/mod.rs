//! Unit tests for the `core-sdk` FRB v2 Control Plane API (`WP-10`, AAA pattern).

mod dto_and_errors;
mod fixtures;
mod local_chat_and_push;
pub(super) mod mock_wire;
mod validation;
mod wave52_media_outbox_tests;
mod wave53_e2ee_media_bridge_tests;

pub(super) use fixtures::runtime_test_lock;
