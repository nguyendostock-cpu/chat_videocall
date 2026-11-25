//! Offline Outbox dispatcher and Batched Watermark Sync engine.

pub mod outbox;
pub mod watermark_sync;

pub use outbox::{
    EnqueuedMessage, MAX_TEXT_MESSAGE_BYTES, OUTBOX_STATUS_FAILED_PERMANENT,
    OUTBOX_STATUS_IN_FLIGHT, OUTBOX_STATUS_PENDING, OutboxDispatcher, OutboxDrainReport,
    OutboxE2eeEncryptor, SEND_STATUS_FAILED_NO_PERMISSION, SEND_STATUS_FAILED_PAYLOAD_TOO_LARGE,
    SEND_STATUS_FAILED_RETRYABLE, SEND_STATUS_SENDING, SEND_STATUS_SENT,
};
pub(crate) use watermark_sync::build_message_preview;
pub use watermark_sync::{
    DEFAULT_FETCH_DELTA_LIMIT, DEFAULT_INLINE_DELTA_THRESHOLD, InboundDecryptResult,
    InboundE2eeDecryptor, MAX_ROOMS_PER_WATERMARK_FRAME, META_LAST_EDIT_CURSOR_MS,
    META_LAST_TOMBSTONE_ID, SyncSummary, WatermarkSyncEngine,
};
