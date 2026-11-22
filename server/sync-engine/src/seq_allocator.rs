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

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use chat_common::clock::{Clock, SystemClock};
use chat_common::config::MAX_TEXT_BYTES;
use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chrono::{DateTime, Duration, Utc};
use sqlx::{FromRow, PgPool};
use tracing::{debug, info};
use uuid::Uuid;

/// Retention duration for cross-midnight `message_idempotency` records (72 hours).
pub const IDEMPOTENCY_TTL_HOURS: i64 = 72;

/// SQL: Step 1 & Step 3 idempotency lookup (unpartitioned global PK across midnight boundaries).
pub const SQL_LOOKUP_IDEMPOTENCY: &str = "\
SELECT conversation_id, sender_id, client_msg_id, server_msg_id, \
       timeline_epoch, seq_id, msg_created_at \
FROM message_idempotency \
WHERE conversation_id = $1 AND sender_id = $2 AND client_msg_id = $3";

/// SQL: Step 2 per-conversation row lock (`FOR UPDATE`).
pub const SQL_LOCK_CONVERSATION: &str = "\
SELECT head_seq_id, timeline_epoch \
FROM conversations \
WHERE id = $1 \
FOR UPDATE";

/// SQL: Step 4a bump `conversations.head_seq_id` and `last_message_at`.
pub const SQL_UPDATE_CONVERSATION_HEAD: &str = "\
UPDATE conversations \
SET head_seq_id = $2, last_message_at = $3, updated_at = $3 \
WHERE id = $1";

/// SQL: Step 4b persist cross-midnight idempotency guard record.
pub const SQL_INSERT_IDEMPOTENCY: &str = "\
INSERT INTO message_idempotency ( \
    conversation_id, sender_id, client_msg_id, server_msg_id, \
    timeline_epoch, seq_id, msg_created_at, expires_at \
) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)";

/// SQL: Step 4c insert into daily-partitioned `messages` table.
pub const SQL_INSERT_MESSAGE: &str = "\
INSERT INTO messages ( \
    conversation_id, timeline_epoch, seq_id, created_at, \
    server_msg_id, sender_id, client_msg_id, msg_type, \
    body_text, media_id, reply_to_msg_id, metadata_json \
) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12::JSONB)";

/// Allowed database `messages.msg_type` values matching `chk_messages_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Text,
    Media,
    CallEvent,
    SystemGroup,
}

impl MessageKind {
    /// Canonical database string (`chk_messages_type`).
    #[must_use]
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Text => "TEXT",
            Self::Media => "MEDIA",
            Self::CallEvent => "CALL_EVENT",
            Self::SystemGroup => "SYSTEM_GROUP",
        }
    }

    /// Parses from the database `msg_type` column.
    pub fn from_db_str(value: &str) -> Result<Self, AppError> {
        match value {
            "TEXT" => Ok(Self::Text),
            "MEDIA" => Ok(Self::Media),
            "CALL_EVENT" => Ok(Self::CallEvent),
            "SYSTEM_GROUP" => Ok(Self::SystemGroup),
            _ => Err(AppError::InvalidInput {
                message: format!("unsupported msg_type: {value}"),
            }),
        }
    }

    /// Converts from a Protobuf `chat.v1.MessageType`.
    pub fn from_proto(value: proto::MessageType) -> Result<Self, AppError> {
        match value {
            proto::MessageType::Text => Ok(Self::Text),
            proto::MessageType::Media => Ok(Self::Media),
            proto::MessageType::CallEvent => Ok(Self::CallEvent),
            proto::MessageType::SystemGroup => Ok(Self::SystemGroup),
            proto::MessageType::Unspecified => Err(AppError::InvalidInput {
                message: "message type must be specified".to_owned(),
            }),
        }
    }

    /// Converts into a Protobuf `chat.v1.MessageType`.
    #[must_use]
    pub const fn to_proto(self) -> proto::MessageType {
        match self {
            Self::Text => proto::MessageType::Text,
            Self::Media => proto::MessageType::Media,
            Self::CallEvent => proto::MessageType::CallEvent,
            Self::SystemGroup => proto::MessageType::SystemGroup,
        }
    }
}

/// Validated message write input passed into [`SeqAllocator::allocate_message`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocateMessageInput {
    pub conversation_id: Uuid,
    pub sender_id: Uuid,
    pub client_msg_id: Uuid,
    pub msg_type: MessageKind,
    pub body_text: Option<String>,
    pub media_id: Option<Uuid>,
    pub reply_to_msg_id: Option<Uuid>,
    /// Compact JSON object string stored in `messages.metadata_json` (defaults to `"{}"`).
    pub metadata_json: String,
}

impl AllocateMessageInput {
    /// Validates payload constraints before touching the database.
    pub fn validate(&self) -> Result<(), AppError> {
        if self.conversation_id.is_nil() || self.sender_id.is_nil() || self.client_msg_id.is_nil() {
            return Err(AppError::InvalidInput {
                message: "conversation_id, sender_id and client_msg_id must be non-nil UUIDs"
                    .to_owned(),
            });
        }
        if let Some(body) = self.body_text.as_deref()
            && body.len() > MAX_TEXT_BYTES as usize
        {
            return Err(AppError::PayloadTooLarge {
                message: format!("body_text exceeds maximum {MAX_TEXT_BYTES} UTF-8 bytes"),
            });
        }
        match self.msg_type {
            MessageKind::Text => {
                if self.body_text.as_deref().is_none_or(str::is_empty) {
                    return Err(AppError::InvalidInput {
                        message: "TEXT message requires non-empty body_text".to_owned(),
                    });
                }
            }
            MessageKind::Media => {
                if self.media_id.as_ref().is_none_or(Uuid::is_nil) {
                    return Err(AppError::InvalidInput {
                        message: "MEDIA message requires valid media_id".to_owned(),
                    });
                }
            }
            MessageKind::CallEvent | MessageKind::SystemGroup => {}
        }
        if !self.metadata_json.is_empty()
            && serde_json::from_str::<serde_json::Value>(&self.metadata_json).is_err()
        {
            return Err(AppError::InvalidInput {
                message: "metadata_json must be valid JSON".to_owned(),
            });
        }
        Ok(())
    }

    /// Parses and validates a Protobuf [`proto::SendMessageRequest`] for an authenticated sender.
    pub fn from_proto(sender_id: Uuid, req: &proto::SendMessageRequest) -> Result<Self, AppError> {
        let conversation_id =
            Uuid::parse_str(&req.conversation_id).map_err(|_| AppError::InvalidInput {
                message: "invalid conversation_id UUID".to_owned(),
            })?;
        let client_msg_id =
            Uuid::parse_str(&req.client_msg_id).map_err(|_| AppError::InvalidInput {
                message: "invalid client_msg_id UUID".to_owned(),
            })?;
        let proto_type =
            proto::MessageType::try_from(req.msg_type).unwrap_or(proto::MessageType::Unspecified);
        let msg_type = MessageKind::from_proto(proto_type)?;
        let body_text = if req.body_text.is_empty() {
            None
        } else {
            Some(req.body_text.clone())
        };
        let media_id = if req.media_id.is_empty() {
            None
        } else {
            Some(
                Uuid::parse_str(&req.media_id).map_err(|_| AppError::InvalidInput {
                    message: "invalid media_id UUID".to_owned(),
                })?,
            )
        };
        let reply_to_msg_id = if req.reply_to_msg_id.is_empty() {
            None
        } else {
            Some(
                Uuid::parse_str(&req.reply_to_msg_id).map_err(|_| AppError::InvalidInput {
                    message: "invalid reply_to_msg_id UUID".to_owned(),
                })?,
            )
        };

        let input = Self {
            conversation_id,
            sender_id,
            client_msg_id,
            msg_type,
            body_text,
            media_id,
            reply_to_msg_id,
            metadata_json: "{}".to_owned(),
        };
        input.validate()?;
        Ok(input)
    }
}

/// Existing idempotency record returned from `message_idempotency`.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct IdempotencyRecord {
    pub conversation_id: Uuid,
    pub sender_id: Uuid,
    pub client_msg_id: Uuid,
    pub server_msg_id: Uuid,
    pub timeline_epoch: i32,
    pub seq_id: i64,
    pub msg_created_at: DateTime<Utc>,
}

/// Result of atomic sequence allocation and persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocatedMessage {
    pub conversation_id: Uuid,
    pub client_msg_id: Uuid,
    pub server_msg_id: Uuid,
    pub timeline_epoch: u32,
    pub seq_id: u64,
    pub created_at: DateTime<Utc>,
    pub is_duplicate: bool,
}

impl AllocatedMessage {
    /// Builds an [`AllocatedMessage`] from an existing [`IdempotencyRecord`].
    pub fn from_idempotency(record: &IdempotencyRecord) -> Result<Self, AppError> {
        let timeline_epoch = u32::try_from(record.timeline_epoch).map_err(|_| {
            AppError::Internal(Box::new(std::io::Error::other("negative timeline_epoch")))
        })?;
        let seq_id = u64::try_from(record.seq_id)
            .map_err(|_| AppError::Internal(Box::new(std::io::Error::other("negative seq_id"))))?;
        Ok(Self {
            conversation_id: record.conversation_id,
            client_msg_id: record.client_msg_id,
            server_msg_id: record.server_msg_id,
            timeline_epoch,
            seq_id,
            created_at: record.msg_created_at,
            is_duplicate: true,
        })
    }

    /// Converts into a wire [`proto::SendMessageAck`] frame.
    #[must_use]
    pub fn to_proto_ack(&self) -> proto::SendMessageAck {
        proto::SendMessageAck {
            conversation_id: self.conversation_id.to_string(),
            client_msg_id: self.client_msg_id.to_string(),
            server_msg_id: self.server_msg_id.to_string(),
            timeline_epoch: self.timeline_epoch,
            seq_id: self.seq_id,
            created_at_ms: self.created_at.timestamp_millis(),
            is_duplicate: self.is_duplicate,
        }
    }
}

/// Persistence boundary for [`SeqAllocator`].
///
/// Implemented by [`PgSeqStore`] against `PostgreSQL` 18 and by an in-memory store in unit tests.
/// Implementations MUST perform zero network/HTTP/S3/Push calls inside `allocate_under_lock`.
#[async_trait]
pub trait SeqStore: Send + Sync + fmt::Debug {
    /// Step 1: Lock-free fast-path lookup on `message_idempotency`.
    async fn lookup_idempotency(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        client_msg_id: Uuid,
    ) -> Result<Option<IdempotencyRecord>, AppError>;

    /// Steps 2–4: Acquire `FOR UPDATE` on `conversations`, re-check `message_idempotency`,
    /// increment `head_seq_id`, persist idempotency + partitioned `messages` row, and `COMMIT`.
    async fn allocate_under_lock(
        &self,
        input: &AllocateMessageInput,
        server_msg_id: Uuid,
        now: DateTime<Utc>,
        idempotency_expires_at: DateTime<Utc>,
    ) -> Result<AllocatedMessage, AppError>;
}

#[derive(Debug, FromRow)]
struct LockedConversationRow {
    head_seq_id: i64,
    timeline_epoch: i32,
}

/// `PostgreSQL` 18 implementation of [`SeqStore`] using parameterized `sqlx::query` / `query_as`.
#[derive(Debug, Clone)]
pub struct PgSeqStore {
    pool: PgPool,
}

impl PgSeqStore {
    /// Creates a `PostgreSQL` sequence store backed by `pool`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl SeqStore for PgSeqStore {
    async fn lookup_idempotency(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        client_msg_id: Uuid,
    ) -> Result<Option<IdempotencyRecord>, AppError> {
        sqlx::query_as::<_, IdempotencyRecord>(SQL_LOOKUP_IDEMPOTENCY)
            .bind(conversation_id)
            .bind(sender_id)
            .bind(client_msg_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))
    }

    async fn allocate_under_lock(
        &self,
        input: &AllocateMessageInput,
        server_msg_id: Uuid,
        now: DateTime<Utc>,
        idempotency_expires_at: DateTime<Utc>,
    ) -> Result<AllocatedMessage, AppError> {
        // MED-G2-01: Strictly DB-only transaction; zero external I/O inside FOR UPDATE lock.
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        // Step 2: Acquire deterministic per-conversation row lock.
        let conv = sqlx::query_as::<_, LockedConversationRow>(SQL_LOCK_CONVERSATION)
            .bind(input.conversation_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?
            .ok_or(AppError::NotFound)?;

        // Step 3: Double-check `message_idempotency` inside the lock to eliminate concurrent retry races.
        if let Some(existing) = sqlx::query_as::<_, IdempotencyRecord>(SQL_LOOKUP_IDEMPOTENCY)
            .bind(input.conversation_id)
            .bind(input.sender_id)
            .bind(input.client_msg_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?
        {
            tx.commit()
                .await
                .map_err(|err| AppError::Storage(Box::new(err)))?;
            return AllocatedMessage::from_idempotency(&existing);
        }

        // Step 4: Increment `head_seq_id` and persist atomically to `conversations`,
        // `message_idempotency`, and daily-partitioned `messages`.
        let next_seq_i64 = conv.head_seq_id.checked_add(1).ok_or_else(|| {
            AppError::Internal(Box::new(std::io::Error::other("head_seq_id overflow")))
        })?;
        let timeline_epoch = u32::try_from(conv.timeline_epoch).map_err(|_| {
            AppError::Internal(Box::new(std::io::Error::other("negative timeline_epoch")))
        })?;
        let allocated_seq_id = u64::try_from(next_seq_i64)
            .map_err(|_| AppError::Internal(Box::new(std::io::Error::other("negative seq_id"))))?;
        let metadata_json = if input.metadata_json.is_empty() {
            "{}"
        } else {
            input.metadata_json.as_str()
        };

        sqlx::query(SQL_UPDATE_CONVERSATION_HEAD)
            .bind(input.conversation_id)
            .bind(next_seq_i64)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        sqlx::query(SQL_INSERT_IDEMPOTENCY)
            .bind(input.conversation_id)
            .bind(input.sender_id)
            .bind(input.client_msg_id)
            .bind(server_msg_id)
            .bind(conv.timeline_epoch)
            .bind(next_seq_i64)
            .bind(now)
            .bind(idempotency_expires_at)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        sqlx::query(SQL_INSERT_MESSAGE)
            .bind(input.conversation_id)
            .bind(conv.timeline_epoch)
            .bind(next_seq_i64)
            .bind(now)
            .bind(server_msg_id)
            .bind(input.sender_id)
            .bind(input.client_msg_id)
            .bind(input.msg_type.as_db_str())
            .bind(input.body_text.as_deref())
            .bind(input.media_id)
            .bind(input.reply_to_msg_id)
            .bind(metadata_json)
            .execute(&mut *tx)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        tx.commit()
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;

        Ok(AllocatedMessage {
            conversation_id: input.conversation_id,
            client_msg_id: input.client_msg_id,
            server_msg_id,
            timeline_epoch,
            seq_id: allocated_seq_id,
            created_at: now,
            is_duplicate: false,
        })
    }
}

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

        // Step 1: Fast-path lookup without locking `conversations`.
        if let Some(existing) = self
            .store
            .lookup_idempotency(input.conversation_id, input.sender_id, input.client_msg_id)
            .await?
        {
            debug!(
                service = "sync-engine",
                conversation_id = %input.conversation_id,
                seq_id = existing.seq_id,
                "idempotency fast-path hit"
            );
            return AllocatedMessage::from_idempotency(&existing);
        }

        let now = self.clock.now_utc();
        let expires_at = now + Duration::hours(IDEMPOTENCY_TTL_HOURS);
        let server_msg_id = Uuid::now_v7();

        // Steps 2–4: Atomic transaction under `FOR UPDATE` + double-check.
        let allocated = self
            .store
            .allocate_under_lock(input, server_msg_id, now, expires_at)
            .await?;

        info!(
            service = "sync-engine",
            conversation_id = %allocated.conversation_id,
            server_msg_id = %allocated.server_msg_id,
            timeline_epoch = allocated.timeline_epoch,
            seq_id = allocated.seq_id,
            is_duplicate = allocated.is_duplicate,
            "allocated message sequence"
        );

        Ok(allocated)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use async_trait::async_trait;
    use chat_common::clock::FixedClock;
    use chat_common::config::MAX_TEXT_BYTES;
    use chat_common::error::AppError;
    use chat_proto::v1 as proto;
    use chrono::{DateTime, NaiveDate, TimeZone, Utc};
    use tokio::sync::Mutex;
    use uuid::Uuid;

    use super::{
        AllocateMessageInput, AllocatedMessage, IdempotencyRecord, MessageKind,
        SQL_INSERT_IDEMPOTENCY, SQL_INSERT_MESSAGE, SQL_LOCK_CONVERSATION, SQL_LOOKUP_IDEMPOTENCY,
        SeqAllocator, SeqStore,
    };

    #[derive(Debug)]
    struct MockConvState {
        head_seq_id: i64,
        timeline_epoch: i32,
    }

    #[derive(Debug, Clone)]
    struct StoredPartitionRow {
        server_msg_id: Uuid,
        seq_id: i64,
        created_at: DateTime<Utc>,
    }

    #[derive(Debug, Default)]
    struct InMemorySeqState {
        conversations: HashMap<Uuid, MockConvState>,
        /// Unpartitioned global lookup table `(conversation_id, sender_id, client_msg_id)`.
        idempotency: HashMap<(Uuid, Uuid, Uuid), IdempotencyRecord>,
        /// Daily partitioned `messages_YYYY_MM_DD` buckets keyed by UTC date.
        daily_partitions: BTreeMap<NaiveDate, Vec<StoredPartitionRow>>,
    }

    #[derive(Debug)]
    struct InMemorySeqStore {
        state: Mutex<InMemorySeqState>,
        fast_path_hits: AtomicUsize,
        lock_acquisitions: AtomicUsize,
        double_check_hits: AtomicUsize,
        /// Test hook: when true, Step 1 intentionally returns `None` to simulate two concurrent
        /// retries slipping past the lock-free fast-path at the exact same instant.
        bypass_fast_path_once: AtomicBool,
    }

    impl InMemorySeqStore {
        fn with_conversation(conv_id: Uuid, head_seq_id: i64, timeline_epoch: i32) -> Self {
            let mut state = InMemorySeqState::default();
            state.conversations.insert(
                conv_id,
                MockConvState {
                    head_seq_id,
                    timeline_epoch,
                },
            );
            Self {
                state: Mutex::new(state),
                fast_path_hits: AtomicUsize::new(0),
                lock_acquisitions: AtomicUsize::new(0),
                double_check_hits: AtomicUsize::new(0),
                bypass_fast_path_once: AtomicBool::new(false),
            }
        }
    }

    #[async_trait]
    impl SeqStore for Arc<InMemorySeqStore> {
        async fn lookup_idempotency(
            &self,
            conversation_id: Uuid,
            sender_id: Uuid,
            client_msg_id: Uuid,
        ) -> Result<Option<IdempotencyRecord>, AppError> {
            if self.bypass_fast_path_once.swap(false, Ordering::SeqCst) {
                return Ok(None);
            }
            let guard = self.state.lock().await;
            let hit = guard
                .idempotency
                .get(&(conversation_id, sender_id, client_msg_id))
                .cloned();
            if hit.is_some() {
                self.fast_path_hits.fetch_add(1, Ordering::SeqCst);
            }
            Ok(hit)
        }

        async fn allocate_under_lock(
            &self,
            input: &AllocateMessageInput,
            server_msg_id: Uuid,
            now: DateTime<Utc>,
            _idempotency_expires_at: DateTime<Utc>,
        ) -> Result<AllocatedMessage, AppError> {
            let mut guard = self.state.lock().await;
            self.lock_acquisitions.fetch_add(1, Ordering::SeqCst);

            let Some(conv) = guard.conversations.get(&input.conversation_id) else {
                return Err(AppError::NotFound);
            };
            let current_head = conv.head_seq_id;
            let timeline_epoch = conv.timeline_epoch;

            // Step 3: Double-check inside per-room lock.
            if let Some(existing) = guard
                .idempotency
                .get(&(input.conversation_id, input.sender_id, input.client_msg_id))
                .cloned()
            {
                self.double_check_hits.fetch_add(1, Ordering::SeqCst);
                return AllocatedMessage::from_idempotency(&existing);
            }

            // Step 4: Increment `head_seq_id` and write atomically to idempotency + daily partition.
            let next_seq = current_head + 1;
            if let Some(conv_mut) = guard.conversations.get_mut(&input.conversation_id) {
                conv_mut.head_seq_id = next_seq;
            }
            let record = IdempotencyRecord {
                conversation_id: input.conversation_id,
                sender_id: input.sender_id,
                client_msg_id: input.client_msg_id,
                server_msg_id,
                timeline_epoch,
                seq_id: next_seq,
                msg_created_at: now,
            };
            guard.idempotency.insert(
                (input.conversation_id, input.sender_id, input.client_msg_id),
                record,
            );
            guard
                .daily_partitions
                .entry(now.date_naive())
                .or_default()
                .push(StoredPartitionRow {
                    server_msg_id,
                    seq_id: next_seq,
                    created_at: now,
                });

            Ok(AllocatedMessage {
                conversation_id: input.conversation_id,
                client_msg_id: input.client_msg_id,
                server_msg_id,
                timeline_epoch: u32::try_from(timeline_epoch).unwrap(),
                seq_id: u64::try_from(next_seq).unwrap(),
                created_at: now,
                is_duplicate: false,
            })
        }
    }

    fn text_input(conv_id: Uuid, sender_id: Uuid, client_msg_id: Uuid) -> AllocateMessageInput {
        AllocateMessageInput {
            conversation_id: conv_id,
            sender_id,
            client_msg_id,
            msg_type: MessageKind::Text,
            body_text: Some("hello midnight".to_owned()),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: "{}".to_owned(),
        }
    }

    #[tokio::test]
    async fn seq_allocator_deduplicates_retry_across_utc_midnight_partition_boundary() {
        // Arrange: send 50ms before 00:00:00 UTC on 2026-11-21
        let conv_id = Uuid::now_v7();
        let sender_id = Uuid::now_v7();
        let client_msg_id = Uuid::now_v7();
        let before_midnight = Utc.with_ymd_and_hms(2026, 11, 21, 23, 59, 59).unwrap()
            + chrono::Duration::milliseconds(950);
        let after_midnight = Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 0).unwrap()
            + chrono::Duration::milliseconds(200);

        let clock = Arc::new(FixedClock::new(before_midnight));
        let store = Arc::new(InMemorySeqStore::with_conversation(conv_id, 0, 1));
        let allocator = SeqAllocator::new(Arc::clone(&store), Arc::clone(&clock) as Arc<_>);
        let input = text_input(conv_id, sender_id, client_msg_id);

        // Act: initial write on 2026-11-21, then retry after crossing 00:00 UTC into 2026-11-22
        let first = allocator.allocate_message(&input).await.unwrap();
        clock.set(after_midnight);
        let retry = allocator.allocate_message(&input).await.unwrap();

        // Assert: zero duplicate row, zero extra seq_id, fast-path served without FOR UPDATE lock
        assert!(!first.is_duplicate);
        assert!(retry.is_duplicate);
        assert_eq!(retry.server_msg_id, first.server_msg_id);
        assert_eq!(retry.seq_id, 1);
        assert_eq!(retry.timeline_epoch, 1);
        assert_eq!(retry.created_at, before_midnight);
        assert_eq!(store.fast_path_hits.load(Ordering::SeqCst), 1);
        assert_eq!(store.lock_acquisitions.load(Ordering::SeqCst), 1);

        let guard = store.state.lock().await;
        assert_eq!(guard.conversations.get(&conv_id).unwrap().head_seq_id, 1);
        let day1_rows = guard
            .daily_partitions
            .get(&NaiveDate::from_ymd_opt(2026, 11, 21).unwrap())
            .unwrap();
        assert_eq!(day1_rows.len(), 1);
        assert_eq!(day1_rows[0].server_msg_id, first.server_msg_id);
        assert_eq!(day1_rows[0].seq_id, 1);
        assert_eq!(day1_rows[0].created_at, before_midnight);
        assert!(
            !guard
                .daily_partitions
                .contains_key(&NaiveDate::from_ymd_opt(2026, 11, 22).unwrap())
        );
    }

    #[tokio::test]
    async fn seq_allocator_double_check_inside_lock_prevents_concurrent_retry_seq_gap() {
        // Arrange: simulate two concurrent retries both missing fast-path Step 1
        let conv_id = Uuid::now_v7();
        let sender_id = Uuid::now_v7();
        let client_msg_id = Uuid::now_v7();
        let now = Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 1).unwrap();
        let clock = Arc::new(FixedClock::new(now));
        let store = Arc::new(InMemorySeqStore::with_conversation(conv_id, 10, 2));
        let allocator = SeqAllocator::new(Arc::clone(&store), clock);

        let first_input = text_input(conv_id, sender_id, client_msg_id);
        let first = allocator.allocate_message(&first_input).await.unwrap();

        // Act: force Step 1 miss so retry enters Step 2 (`FOR UPDATE`) and hits Step 3 double-check
        store.bypass_fast_path_once.store(true, Ordering::SeqCst);
        let raced_retry = allocator.allocate_message(&first_input).await.unwrap();
        let next_msg = allocator
            .allocate_message(&text_input(conv_id, sender_id, Uuid::now_v7()))
            .await
            .unwrap();

        // Assert: zero duplicate, zero seq_id gap (`11` -> `12`)
        assert_eq!(first.seq_id, 11);
        assert!(raced_retry.is_duplicate);
        assert_eq!(raced_retry.seq_id, 11);
        assert_eq!(raced_retry.server_msg_id, first.server_msg_id);
        assert_eq!(store.double_check_hits.load(Ordering::SeqCst), 1);
        assert!(!next_msg.is_duplicate);
        assert_eq!(next_msg.seq_id, 12);
        assert_eq!(next_msg.timeline_epoch, 2);
    }

    #[tokio::test]
    async fn seq_allocator_rejects_oversized_body_before_touching_store() {
        // Arrange
        let conv_id = Uuid::now_v7();
        let sender_id = Uuid::now_v7();
        let store = Arc::new(InMemorySeqStore::with_conversation(conv_id, 0, 1));
        let allocator = SeqAllocator::new(
            Arc::clone(&store),
            Arc::new(FixedClock::new(
                Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 0).unwrap(),
            )),
        );
        let oversized = AllocateMessageInput {
            conversation_id: conv_id,
            sender_id,
            client_msg_id: Uuid::now_v7(),
            msg_type: MessageKind::Text,
            body_text: Some("a".repeat((MAX_TEXT_BYTES as usize) + 1)),
            media_id: None,
            reply_to_msg_id: None,
            metadata_json: "{}".to_owned(),
        };

        // Act
        let err = allocator.allocate_message(&oversized).await.unwrap_err();

        // Assert
        assert!(matches!(err, AppError::PayloadTooLarge { .. }));
        assert_eq!(store.lock_acquisitions.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn proto_conversion_and_parameterized_sql_invariants_hold() {
        // Arrange
        let sender_id = Uuid::now_v7();
        let conv_id = Uuid::now_v7();
        let client_msg_id = Uuid::now_v7();
        let req = proto::SendMessageRequest {
            conversation_id: conv_id.to_string(),
            client_msg_id: client_msg_id.to_string(),
            msg_type: proto::MessageType::Text as i32,
            body_text: "xin chao".to_owned(),
            media_id: String::new(),
            reply_to_msg_id: String::new(),
            e2ee_ciphertext: Vec::new(),
        };

        // Act
        let parsed = AllocateMessageInput::from_proto(sender_id, &req).unwrap();

        // Assert
        assert_eq!(parsed.conversation_id, conv_id);
        assert_eq!(parsed.client_msg_id, client_msg_id);
        assert!(SQL_LOCK_CONVERSATION.contains("FOR UPDATE"));
        assert!(SQL_LOOKUP_IDEMPOTENCY.contains("message_idempotency"));
        assert!(SQL_INSERT_IDEMPOTENCY.contains("$8"));
        assert!(SQL_INSERT_MESSAGE.contains("$12::JSONB"));
    }
}
