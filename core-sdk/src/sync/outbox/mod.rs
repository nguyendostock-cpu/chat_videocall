//! Offline Outbox dispatcher with `UUIDv7` `client_msg_id`, Per-room FIFO ordering, and
//! Permanent Error Isolation (`WP-07`, `US-009`, `US-016`, `BLK-G2-03`).

mod dispatcher;
mod domain;
mod enqueue;
mod repo;

pub use dispatcher::{OutboxDispatcher, OutboxE2eeEncryptor};
pub use domain::{
    EnqueuedMessage, MAX_TEXT_MESSAGE_BYTES, OUTBOX_STATUS_FAILED_PERMANENT,
    OUTBOX_STATUS_IN_FLIGHT, OUTBOX_STATUS_PENDING, OutboxDrainReport,
    SEND_STATUS_FAILED_NO_PERMISSION, SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE,
    SEND_STATUS_FAILED_RETRYABLE, SEND_STATUS_SENDING, SEND_STATUS_SENT,
};
pub use enqueue::OutboundMediaMeta;

#[cfg(test)]
mod tests;
