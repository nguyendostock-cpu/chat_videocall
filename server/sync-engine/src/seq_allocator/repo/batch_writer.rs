//! Sharded micro-batched single-roundtrip `PostgreSQL` 18 write CTE for [`super::PgSeqStore`]
//! (`BUG-P1-005`).

use std::collections::HashMap;
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use tokio::sync::{mpsc, oneshot};
use tracing::debug;
use uuid::Uuid;

use chat_common::error::AppError;

use super::super::domain::{AllocateMessageInput, AllocatedMessage};
use super::batch_sql::{
    BatchAllocRow, SQL_BATCH_ALLOCATE_CTE, SQL_LOCK_CONVERSATIONS_BATCH, decode_alloc_row,
};
use crate::map_sqlx_error;

const PG_SEQ_SHARDS: usize = 4;
const MAX_BATCH_SIZE: usize = 64;
const SHARD_CHANNEL_CAPACITY: usize = 512;

#[derive(Debug)]
pub(super) struct BatchRequest {
    input: AllocateMessageInput,
    server_msg_id: Uuid,
    now: DateTime<Utc>,
    idempotency_expires_at: DateTime<Utc>,
    reply_tx: oneshot::Sender<Result<AllocatedMessage, AppError>>,
}

struct UniqueBatchEntry {
    request: BatchRequest,
    duplicate_waiters: Vec<oneshot::Sender<Result<AllocatedMessage, AppError>>>,
}

struct BatchColumns {
    ords: Vec<i32>,
    conversation_ids: Vec<Uuid>,
    sender_ids: Vec<Uuid>,
    client_msg_ids: Vec<Uuid>,
    server_msg_ids: Vec<Uuid>,
    msg_types: Vec<&'static str>,
    body_texts: Vec<Option<String>>,
    media_ids: Vec<Option<Uuid>>,
    reply_to_msg_ids: Vec<Option<Uuid>>,
    metadata_jsons: Vec<String>,
    created_ats: Vec<DateTime<Utc>>,
    expires_ats: Vec<DateTime<Utc>>,
}

/// Routes a single allocation request into its deterministic shard worker and awaits commit.
pub(super) async fn enqueue_and_await(
    pool: &PgPool,
    shards_cell: &OnceLock<Vec<mpsc::Sender<BatchRequest>>>,
    input: &AllocateMessageInput,
    server_msg_id: Uuid,
    now: DateTime<Utc>,
    idempotency_expires_at: DateTime<Utc>,
) -> Result<AllocatedMessage, AppError> {
    let shards = ensure_shards(pool, shards_cell);
    let shard_idx =
        usize::try_from(input.conversation_id.as_u128() % (PG_SEQ_SHARDS as u128)).unwrap_or(0);
    let tx = shards.get(shard_idx).ok_or(AppError::ExternalUnavailable {
        service: "postgres",
    })?;

    let (reply_tx, reply_rx) = oneshot::channel();
    let req = BatchRequest {
        input: input.clone(),
        server_msg_id,
        now,
        idempotency_expires_at,
        reply_tx,
    };
    tx.send(req)
        .await
        .map_err(|_| AppError::ExternalUnavailable {
            service: "postgres",
        })?;
    reply_rx.await.map_err(|_| AppError::ExternalUnavailable {
        service: "postgres",
    })?
}

fn ensure_shards<'a>(
    pool: &PgPool,
    shards_cell: &'a OnceLock<Vec<mpsc::Sender<BatchRequest>>>,
) -> &'a [mpsc::Sender<BatchRequest>] {
    shards_cell.get_or_init(|| {
        let mut senders = Vec::with_capacity(PG_SEQ_SHARDS);
        for _ in 0..PG_SEQ_SHARDS {
            let (tx, rx) = mpsc::channel(SHARD_CHANNEL_CAPACITY);
            tokio::spawn(run_shard_worker(pool.clone(), rx));
            senders.push(tx);
        }
        senders
    })
}

async fn run_shard_worker(pool: PgPool, mut rx: mpsc::Receiver<BatchRequest>) {
    let mut raw_batch = Vec::with_capacity(MAX_BATCH_SIZE);
    while let Some(first) = rx.recv().await {
        raw_batch.push(first);
        while raw_batch.len() < MAX_BATCH_SIZE {
            match rx.try_recv() {
                Ok(req) => raw_batch.push(req),
                Err(_) => break,
            }
        }
        let entries = dedup_and_sort_batch(std::mem::take(&mut raw_batch));
        process_entries(&pool, entries).await;
    }
}

fn dedup_and_sort_batch(raw: Vec<BatchRequest>) -> Vec<UniqueBatchEntry> {
    let mut index_by_key: HashMap<(Uuid, Uuid, Uuid), usize> = HashMap::with_capacity(raw.len());
    let mut entries: Vec<UniqueBatchEntry> = Vec::with_capacity(raw.len());

    for req in raw {
        let key = (
            req.input.conversation_id,
            req.input.sender_id,
            req.input.client_msg_id,
        );
        if let Some(&idx) = index_by_key.get(&key)
            && let Some(leader) = entries.get_mut(idx)
        {
            leader.duplicate_waiters.push(req.reply_tx);
        } else {
            let idx = entries.len();
            index_by_key.insert(key, idx);
            entries.push(UniqueBatchEntry {
                request: req,
                duplicate_waiters: Vec::new(),
            });
        }
    }

    entries.sort_by_key(|entry| entry.request.input.conversation_id);
    entries
}

async fn process_entries(pool: &PgPool, entries: Vec<UniqueBatchEntry>) {
    if entries.is_empty() {
        return;
    }
    let mut conv_ids: Vec<Uuid> = entries
        .iter()
        .map(|entry| entry.request.input.conversation_id)
        .collect();
    conv_ids.dedup();
    let cols = build_batch_columns(&entries);

    match execute_batch_tx(pool, &conv_ids, cols).await {
        Ok(rows) => dispatch_batch_results(entries, rows),
        Err(err) => fail_all_entries(entries, &err),
    }
}

fn build_batch_columns(entries: &[UniqueBatchEntry]) -> BatchColumns {
    let cap = entries.len();
    let mut cols = BatchColumns {
        ords: Vec::with_capacity(cap),
        conversation_ids: Vec::with_capacity(cap),
        sender_ids: Vec::with_capacity(cap),
        client_msg_ids: Vec::with_capacity(cap),
        server_msg_ids: Vec::with_capacity(cap),
        msg_types: Vec::with_capacity(cap),
        body_texts: Vec::with_capacity(cap),
        media_ids: Vec::with_capacity(cap),
        reply_to_msg_ids: Vec::with_capacity(cap),
        metadata_jsons: Vec::with_capacity(cap),
        created_ats: Vec::with_capacity(cap),
        expires_ats: Vec::with_capacity(cap),
    };
    for (idx, entry) in entries.iter().enumerate() {
        let req = &entry.request;
        cols.ords.push(i32::try_from(idx).unwrap_or(i32::MAX));
        cols.conversation_ids.push(req.input.conversation_id);
        cols.sender_ids.push(req.input.sender_id);
        cols.client_msg_ids.push(req.input.client_msg_id);
        cols.server_msg_ids.push(req.server_msg_id);
        cols.msg_types.push(req.input.msg_type.as_db_str());
        cols.body_texts.push(req.input.body_text.clone());
        cols.media_ids.push(req.input.media_id);
        cols.reply_to_msg_ids.push(req.input.reply_to_msg_id);
        cols.metadata_jsons
            .push(req.input.normalized_metadata_json().to_owned());
        cols.created_ats.push(req.now);
        cols.expires_ats.push(req.idempotency_expires_at);
    }
    cols
}

async fn execute_batch_tx(
    pool: &PgPool,
    conv_ids: &[Uuid],
    cols: BatchColumns,
) -> Result<Vec<BatchAllocRow>, AppError> {
    let mut tx = pool.begin().await.map_err(map_sqlx_error)?;

    sqlx::query(SQL_LOCK_CONVERSATIONS_BATCH)
        .bind(conv_ids)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;

    let rows = sqlx::query_as::<_, BatchAllocRow>(SQL_BATCH_ALLOCATE_CTE)
        .bind(&cols.ords)
        .bind(&cols.conversation_ids)
        .bind(&cols.sender_ids)
        .bind(&cols.client_msg_ids)
        .bind(&cols.server_msg_ids)
        .bind(&cols.msg_types)
        .bind(&cols.body_texts)
        .bind(&cols.media_ids)
        .bind(&cols.reply_to_msg_ids)
        .bind(&cols.metadata_jsons)
        .bind(&cols.created_ats)
        .bind(&cols.expires_ats)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;

    tx.commit().await.map_err(map_sqlx_error)?;
    Ok(rows)
}

fn dispatch_batch_results(entries: Vec<UniqueBatchEntry>, rows: Vec<BatchAllocRow>) {
    let mut rows_by_ord: HashMap<i32, BatchAllocRow> =
        rows.into_iter().map(|row| (row.ord, row)).collect();

    for (idx, entry) in entries.into_iter().enumerate() {
        let ord = i32::try_from(idx).unwrap_or(i32::MAX);
        let outcome = decode_alloc_row(
            rows_by_ord.remove(&ord),
            entry.request.input.conversation_id,
            entry.request.input.client_msg_id,
        );
        match outcome {
            Ok(allocated) => {
                for waiter in entry.duplicate_waiters {
                    let mut dup = allocated.clone();
                    dup.is_duplicate = true;
                    send_reply(waiter, Ok(dup));
                }
                send_reply(entry.request.reply_tx, Ok(allocated));
            }
            Err(err) => {
                for waiter in entry.duplicate_waiters {
                    send_reply(waiter, Err(clone_batch_error(&err)));
                }
                send_reply(entry.request.reply_tx, Err(err));
            }
        }
    }
}

fn fail_all_entries(entries: Vec<UniqueBatchEntry>, err: &AppError) {
    for entry in entries {
        for waiter in entry.duplicate_waiters {
            send_reply(waiter, Err(clone_batch_error(err)));
        }
        send_reply(entry.request.reply_tx, Err(clone_batch_error(err)));
    }
}

fn clone_batch_error(err: &AppError) -> AppError {
    match err {
        AppError::InvalidInput { message } => AppError::InvalidInput {
            message: message.clone(),
        },
        AppError::Auth { code } => AppError::Auth { code: *code },
        AppError::Forbidden => AppError::Forbidden,
        AppError::NotFound => AppError::NotFound,
        AppError::Conflict { message } => AppError::Conflict {
            message: message.clone(),
        },
        AppError::RateLimited { retry_after_secs } => AppError::RateLimited {
            retry_after_secs: *retry_after_secs,
        },
        AppError::PayloadTooLarge { message } => AppError::PayloadTooLarge {
            message: message.clone(),
        },
        AppError::QuotaExceeded => AppError::QuotaExceeded,
        AppError::MediaExpired => AppError::MediaExpired,
        AppError::UpgradeRequired => AppError::UpgradeRequired,
        AppError::RoomCapacityReached => AppError::RoomCapacityReached,
        AppError::ExternalUnavailable { service } => AppError::ExternalUnavailable { service },
        AppError::Storage(src) => {
            AppError::Storage(Box::new(std::io::Error::other(src.to_string())))
        }
        AppError::Internal(src) => {
            AppError::Internal(Box::new(std::io::Error::other(src.to_string())))
        }
    }
}

fn send_reply(
    reply_tx: oneshot::Sender<Result<AllocatedMessage, AppError>>,
    result: Result<AllocatedMessage, AppError>,
) {
    if reply_tx.send(result).is_err() {
        debug!(
            service = "sync-engine",
            "seq batch caller dropped before receiving allocation result"
        );
    }
}
