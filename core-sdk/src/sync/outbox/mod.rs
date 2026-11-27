//! Offline Outbox dispatcher with `UUIDv7` `client_msg_id`, Per-room FIFO ordering,
//! Offline-First `SEND_MEDIA` upload worker, and Permanent Error Isolation (`WP-07`, `US-009`,
//! `US-016`, `BLK-G2-03`, Wave 5.2 `M2`).

mod ack;
mod dispatcher;
mod domain;
pub(crate) mod e2ee_media_meta;
mod enqueue;
mod media_upload_e2ee;
mod media_upload_worker;
mod repo;

pub use dispatcher::{OutboxDispatcher, OutboxE2eeEncryptor};
pub use domain::{
    EnqueuedMessage, MAX_TEXT_MESSAGE_BYTES, OUTBOX_STATUS_FAILED_PERMANENT,
    OUTBOX_STATUS_IN_FLIGHT, OUTBOX_STATUS_PENDING, OutboundMediaMeta, OutboxDrainReport,
    PAYLOAD_TYPE_SEND_MEDIA, SEND_STATUS_FAILED_NO_PERMISSION,
    SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE, SEND_STATUS_FAILED_RETRYABLE, SEND_STATUS_SENDING,
    SEND_STATUS_SENT, StagedOutboundMedia,
};

#[cfg(test)]
mod tests;
