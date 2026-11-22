//! Cross-midnight idempotent `seq_id` allocator (`WP-01`, `US-009`, `MED-G2-01`).
//!
//! Enforces the 4-step atomic write flow from `database-design.md` §1.3:
//! 1. Lock-free fast-path lookup in unpartitioned `message_idempotency`.
//! 2. `BEGIN` + `SELECT head_seq_id, timeline_epoch FROM conversations WHERE id = $1 FOR UPDATE`.
//! 3. Double-check `message_idempotency` inside the lock to defeat concurrent retry races.
//! 4. Increment `head_seq_id`, insert `message_idempotency` (72h TTL) and partitioned `messages`,
//!    then `COMMIT`.
//!
//! **Concurrency Guardrail (`MED-G2-01`)**: Zero network/HTTP/S3/Push/Broker calls are permitted
//! inside the `FOR UPDATE` transaction. Callers publish to [`crate::broker::MessageBroker`]
//! strictly after `allocate_message` commits and returns.

use std::sync::Arc;

use sqlx::PgPool;
use tracing::debug;
use uuid::Uuid;

use chat_common::clock::{Clock, SystemClock};
use chat_common::error::AppError;

mod domain;
mod repo;

pub use domain::{AllocateMessageInput, AllocatedMessage, IDEMPOTENCY_TTL_HOURS, MessageKind};
pub use repo::{
    IdempotencyRecord, PgSeqStore, SQL_INSERT_IDEMPOTENCY, SQL_INSERT_MESSAGE,
    SQL_LOCK_CONVERSATION, SQL_LOOKUP_IDEMPOTENCY, SQL_UPDATE_CONVERSATION_HEAD, SeqStore,
};

use domain::compute_idempotency_expiry;

/// Orchestrates cross-midnight idempotent `seq_id` allocation with injectable [`Clock`].
#[derive(Debug)]
pub struct SeqAllocator<S: SeqStore> {
    store: S,
    clock: Arc<dyn Clock>,
}

impl SeqAllocator<PgSeqStore> {
    /// Convenience constructor wired to a `PostgreSQL` pool and [`SystemClock`].
    #[must_use]
    pub fn from_pool(pool: PgPool) -> Self {
        Self::new(PgSeqStore::new(pool), Arc::new(SystemClock))
    }
}

impl<S: SeqStore> SeqAllocator<S> {
    /// Creates an allocator with explicit store and injectable clock.
    #[must_use]
    pub fn new(store: S, clock: Arc<dyn Clock>) -> Self {
        Self { store, clock }
    }

    /// Returns `true` when the underlying store advances the sender's read cursor atomically
    /// during message commit so post-commit fanout can skip a redundant cursor `UPDATE`.
    #[must_use]
    pub fn advances_sender_read_cursor_on_write(&self) -> bool {
        self.store.advances_sender_read_cursor_on_write()
    }

    /// Allocates a gap-free `seq_id` and persists the message atomically.
    ///
    /// - Returns `is_duplicate = true` with original `(server_msg_id, timeline_epoch, seq_id)`
    ///   for retries — including retries that cross the `00:00:00 UTC` daily partition boundary.
    /// - Performs zero external network/HTTP/S3/Push calls inside the database lock (`MED-G2-01`).
    pub async fn allocate_message(
        &self,
        input: &AllocateMessageInput,
    ) -> Result<AllocatedMessage, AppError> {
        input.validate()?;

        let now = self.clock.now_utc();
        let expires_at = compute_idempotency_expiry(now);
        let server_msg_id = Uuid::now_v7();

        if let Some(allocated) = self
            .store
            .allocate_message_direct(input, server_msg_id, now, expires_at)
            .await?
        {
            log_allocated_message(&allocated);
            return Ok(allocated);
        }

        // Step 1: Fallback lock-free lookup for in-memory / mock stores.
        if let Some(existing) = self
            .store
            .lookup_idempotency(input.conversation_id, input.sender_id, input.client_msg_id)
            .await?
        {
            log_fast_path_hit(input.conversation_id, existing.seq_id);
            return AllocatedMessage::from_idempotency(&existing);
        }

        // Steps 2–4: Atomic transaction under `FOR UPDATE` + double-check.
        let allocated = self
            .store
            .allocate_under_lock(input, server_msg_id, now, expires_at)
            .await?;

        log_allocated_message(&allocated);
        Ok(allocated)
    }
}

fn log_fast_path_hit(conversation_id: Uuid, seq_id: i64) {
    debug!(
        service = "sync-engine",
        conversation_id = %conversation_id,
        seq_id,
        "idempotency fast-path hit"
    );
}

fn log_allocated_message(allocated: &AllocatedMessage) {
    debug!(
        service = "sync-engine",
        conversation_id = %allocated.conversation_id,
        server_msg_id = %allocated.server_msg_id,
        timeline_epoch = allocated.timeline_epoch,
        seq_id = allocated.seq_id,
        is_duplicate = allocated.is_duplicate,
        "allocated message sequence"
    );
}

#[cfg(test)]
mod tests;
