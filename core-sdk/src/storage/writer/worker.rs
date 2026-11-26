//! Dedicated Single-Writer OS thread loop, command dispatcher, and WAL maintenance.

use rusqlite::Connection;
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, warn};

use crate::storage::StorageError;

use super::commands::{WriteBatchConfig, WriteCommand};
use super::{conversations_sql, maintenance_ops, messages_sql};

pub(super) fn writer_thread_loop(
    mut conn: Connection,
    mut rx: mpsc::Receiver<WriteCommand>,
    config: WriteBatchConfig,
) {
    let chunk_size = config.normalized_chunk_size();
    let auto_checkpoint_threshold = config.auto_checkpoint_writes.max(1);
    let mut writes_since_checkpoint: usize = 0;

    while let Some(cmd) = rx.blocking_recv() {
        if let WriteCommand::Shutdown { reply } = cmd {
            let res = maintenance_ops::exec_wal_checkpoint(&conn, "PASSIVE").map(|_| ());
            drop(conn);
            let _ = reply.send(res);
            return;
        }
        let mut written_rows: usize = 0;
        let should_stop = handle_write_command(
            &mut conn,
            cmd,
            chunk_size,
            &mut written_rows,
            &mut writes_since_checkpoint,
        );

        if should_stop {
            break;
        }

        writes_since_checkpoint = writes_since_checkpoint.saturating_add(written_rows);
        if writes_since_checkpoint >= auto_checkpoint_threshold {
            run_auto_passive_checkpoint(&conn);
            writes_since_checkpoint = 0;
        }
    }
}

fn run_auto_passive_checkpoint(conn: &Connection) {
    match maintenance_ops::exec_wal_checkpoint(conn, "PASSIVE") {
        Ok(stats) => log_passive_checkpoint_ok(&stats),
        Err(err) => log_passive_checkpoint_err(&err),
    }
}

fn log_passive_checkpoint_ok(stats: &super::WalCheckpointStats) {
    debug!(
        target: "core_sdk::storage::writer",
        busy = stats.busy,
        log_pages = stats.log_pages,
        checkpointed_pages = stats.checkpointed_pages,
        "auto wal_checkpoint(PASSIVE) completed"
    );
}

fn log_passive_checkpoint_err(err: &StorageError) {
    warn!(
        target: "core_sdk::storage::writer",
        error = %err,
        "auto wal_checkpoint(PASSIVE) failed"
    );
}

fn reply_one<T>(
    res: Result<T, StorageError>,
    reply: oneshot::Sender<Result<T, StorageError>>,
    written_rows: &mut usize,
) {
    if res.is_ok() {
        *written_rows = 1;
    }
    let _ = reply.send(res);
}

fn handle_write_command(
    conn: &mut Connection,
    cmd: WriteCommand,
    chunk_size: usize,
    written_rows: &mut usize,
    writes_since_checkpoint: &mut usize,
) -> bool {
    match cmd {
        WriteCommand::CheckpointPassive { reply } => {
            let res = maintenance_ops::exec_wal_checkpoint(conn, "PASSIVE");
            if res.is_ok() {
                *writes_since_checkpoint = 0;
            }
            let _ = reply.send(res);
            false
        }
        WriteCommand::RunIdleMaintenance {
            vacuum_pages,
            reply,
        } => {
            let res = maintenance_ops::exec_idle_maintenance(conn, vacuum_pages);
            if res.is_ok() {
                *writes_since_checkpoint = 0;
            }
            let _ = reply.send(res);
            false
        }
        WriteCommand::RunIncrementalVacuumStep {
            pages,
            run_checkpoint,
            reply,
        } => {
            let res = maintenance_ops::exec_incremental_vacuum_step(conn, pages, run_checkpoint);
            if res.is_ok() && run_checkpoint {
                *writes_since_checkpoint = 0;
            }
            let _ = reply.send(res);
            false
        }
        WriteCommand::Shutdown { reply } => {
            let res = maintenance_ops::exec_wal_checkpoint(conn, "PASSIVE").map(|_| ());
            let _ = reply.send(res);
            true
        }
        other => {
            dispatch_conversation_command(conn, other, chunk_size, written_rows);
            false
        }
    }
}

fn dispatch_conversation_command(
    conn: &mut Connection,
    cmd: WriteCommand,
    chunk_size: usize,
    written_rows: &mut usize,
) {
    match cmd {
        WriteCommand::SetLocalMeta { key, value, reply } => {
            let r = conversations_sql::set_local_meta(conn, &key, &value);
            reply_one(r, reply, written_rows);
        }
        WriteCommand::DeleteLocalMeta { key, reply } => {
            let r = conversations_sql::delete_local_meta(conn, &key);
            reply_one(r, reply, written_rows);
        }
        WriteCommand::UpsertUserCache { user, reply } => {
            reply_one(
                conversations_sql::upsert_user_cache(conn, &user),
                reply,
                written_rows,
            );
        }
        WriteCommand::UpsertConversation { conv, reply } => {
            reply_one(
                conversations_sql::upsert_conversation(conn, &conv),
                reply,
                written_rows,
            );
        }
        WriteCommand::DeleteConversation {
            conversation_id,
            reply,
        } => {
            let r = conversations_sql::delete_conversation(conn, &conversation_id);
            reply_one(r, reply, written_rows);
        }
        WriteCommand::UpsertConversationMember { member, reply } => {
            let r = conversations_sql::upsert_conversation_member(conn, &member);
            reply_one(r, reply, written_rows);
        }
        WriteCommand::RemoveConversationMember {
            conversation_id,
            user_id,
            reply,
        } => {
            let r = conversations_sql::remove_conversation_member(conn, &conversation_id, &user_id);
            reply_one(r, reply, written_rows);
        }
        WriteCommand::UpsertSyncState { state, reply } => {
            reply_one(
                conversations_sql::upsert_sync_state(conn, &state),
                reply,
                written_rows,
            );
        }
        other => dispatch_message_command(conn, other, chunk_size, written_rows),
    }
}

fn dispatch_message_command(
    conn: &mut Connection,
    cmd: WriteCommand,
    chunk_size: usize,
    written_rows: &mut usize,
) {
    match cmd {
        WriteCommand::InsertMessage { msg, reply } => {
            reply_one(
                messages_sql::insert_message(conn, &msg),
                reply,
                written_rows,
            );
        }
        WriteCommand::UpsertMessagesBatch { messages, reply } => {
            let res = messages_sql::exec_messages_batch(conn, &messages, chunk_size);
            if let Ok(count) = res {
                *written_rows = count;
            }
            let _ = reply.send(res);
        }
        WriteCommand::AckOptimisticMessage {
            conversation_id,
            client_msg_id,
            server_msg_id,
            timeline_epoch,
            seq_id,
            reply,
        } => {
            let res = messages_sql::ack_optimistic_message(
                conn,
                &conversation_id,
                &client_msg_id,
                &server_msg_id,
                timeline_epoch,
                seq_id,
            );
            reply_one(res, reply, written_rows);
        }
        WriteCommand::EditMessage {
            conversation_id,
            server_msg_id,
            new_body_text,
            edited_at_ms,
            new_metadata_json,
            reply,
        } => {
            let res = messages_sql::edit_message(
                conn,
                &conversation_id,
                &server_msg_id,
                new_body_text.as_deref(),
                edited_at_ms,
                new_metadata_json.as_deref(),
            );
            reply_one(res, reply, written_rows);
        }
        other => dispatch_marker_or_outbox_command(conn, other, written_rows),
    }
}

fn dispatch_marker_or_outbox_command(
    conn: &mut Connection,
    cmd: WriteCommand,
    written_rows: &mut usize,
) {
    match cmd {
        WriteCommand::RevokeMessage {
            conversation_id,
            server_msg_id,
            revoked_at_ms,
            reply,
        } => {
            let res =
                messages_sql::revoke_message(conn, &conversation_id, &server_msg_id, revoked_at_ms);
            reply_one(res, reply, written_rows);
        }
        WriteCommand::InsertTimelineMarker { marker, reply } => {
            let res = messages_sql::insert_timeline_marker(conn, &marker);
            if matches!(res, Ok(true)) {
                *written_rows = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::EnqueueOutbox { item, reply } => {
            reply_one(
                messages_sql::enqueue_outbox(conn, &item),
                reply,
                written_rows,
            );
        }
        WriteCommand::UpdateOutboxState {
            client_msg_id,
            status,
            attempt_count,
            next_retry_at_ms,
            last_error_code,
            reply,
        } => {
            let res = messages_sql::update_outbox_state(
                conn,
                &client_msg_id,
                &status,
                attempt_count,
                next_retry_at_ms,
                last_error_code.as_deref(),
            );
            reply_one(res, reply, written_rows);
        }
        WriteCommand::DeleteOutboxItem {
            client_msg_id,
            reply,
        } => {
            let res = messages_sql::delete_outbox_item(conn, &client_msg_id);
            reply_one(res, reply, written_rows);
        }
        other => dispatch_media_cache_command(conn, other, written_rows),
    }
}

fn dispatch_media_cache_command(
    conn: &mut Connection,
    cmd: WriteCommand,
    written_rows: &mut usize,
) {
    match cmd {
        WriteCommand::UpsertMediaCache { media, reply } => {
            reply_one(
                conversations_sql::upsert_media_cache(conn, &media),
                reply,
                written_rows,
            );
        }
        WriteCommand::EvictMediaCacheEntries { media_ids, reply } => {
            let res = conversations_sql::evict_media_cache_entries(conn, &media_ids);
            if let Ok(count) = res {
                *written_rows = count;
            }
            let _ = reply.send(res);
        }
        WriteCommand::HealLegacyConversationPreviews {
            current_user_id,
            reply,
        } => {
            let res = maintenance_ops::exec_heal_legacy_previews(conn, current_user_id.as_deref());
            if let Ok(count) = res {
                *written_rows = count;
            }
            let _ = reply.send(res);
        }
        WriteCommand::RefreshConversationPreview {
            conversation_id,
            current_user_id,
            reply,
        } => {
            let res = maintenance_ops::exec_refresh_conversation_preview(
                conn,
                &conversation_id,
                current_user_id.as_deref(),
            );
            reply_one(res, reply, written_rows);
        }
        _ => {}
    }
}
