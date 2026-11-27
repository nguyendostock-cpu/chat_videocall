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
        let stop = handle_write_command(
            &mut conn,
            cmd,
            chunk_size,
            &mut written_rows,
            &mut writes_since_checkpoint,
        );
        if stop {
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
        Ok(stats) => log_auto_checkpoint_ok(&stats),
        Err(err) => log_auto_checkpoint_err(&err),
    }
}

fn log_auto_checkpoint_ok(stats: &crate::storage::WalCheckpointStats) {
    debug!(
        target: "core_sdk::storage::writer",
        busy = stats.busy,
        log_pages = stats.log_pages,
        checkpointed_pages = stats.checkpointed_pages,
        "auto wal_checkpoint(PASSIVE) completed"
    );
}

fn log_auto_checkpoint_err(err: &StorageError) {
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
            let _ = reply.send(maintenance_ops::exec_wal_checkpoint(conn, "PASSIVE").map(|_| ()));
            true
        }
        other => {
            dispatch_meta_and_conv(conn, other, chunk_size, written_rows);
            false
        }
    }
}

fn dispatch_meta_and_conv(
    conn: &mut Connection,
    cmd: WriteCommand,
    chunk_size: usize,
    written: &mut usize,
) {
    match cmd {
        WriteCommand::SetLocalMeta { key, value, reply } => {
            reply_one(
                conversations_sql::set_local_meta(conn, &key, &value),
                reply,
                written,
            );
        }
        WriteCommand::DeleteLocalMeta { key, reply } => {
            reply_one(
                conversations_sql::delete_local_meta(conn, &key),
                reply,
                written,
            );
        }
        WriteCommand::UpsertUserCache { user, reply } => {
            reply_one(
                conversations_sql::upsert_user_cache(conn, &user),
                reply,
                written,
            );
        }
        WriteCommand::UpsertConversation { conv, reply } => {
            reply_one(
                conversations_sql::upsert_conversation(conn, &conv),
                reply,
                written,
            );
        }
        WriteCommand::DeleteConversation {
            conversation_id,
            reply,
        } => {
            reply_one(
                conversations_sql::delete_conversation(conn, &conversation_id),
                reply,
                written,
            );
        }
        other => dispatch_member_and_sync(conn, other, chunk_size, written),
    }
}

fn dispatch_member_and_sync(
    conn: &mut Connection,
    cmd: WriteCommand,
    chunk_size: usize,
    written: &mut usize,
) {
    match cmd {
        WriteCommand::UpsertConversationMember { member, reply } => {
            reply_one(
                conversations_sql::upsert_conversation_member(conn, &member),
                reply,
                written,
            );
        }
        WriteCommand::RemoveConversationMember {
            conversation_id,
            user_id,
            reply,
        } => {
            reply_one(
                conversations_sql::remove_conversation_member(conn, &conversation_id, &user_id),
                reply,
                written,
            );
        }
        WriteCommand::UpsertSyncState { state, reply } => {
            reply_one(
                conversations_sql::upsert_sync_state(conn, &state),
                reply,
                written,
            );
        }
        other => dispatch_message_command(conn, other, chunk_size, written),
    }
}

fn dispatch_message_command(
    conn: &mut Connection,
    cmd: WriteCommand,
    chunk_size: usize,
    written: &mut usize,
) {
    match cmd {
        WriteCommand::InsertMessage { msg, reply } => {
            reply_one(messages_sql::insert_message(conn, &msg), reply, written);
        }
        WriteCommand::UpsertMessagesBatch { messages, reply } => {
            let res = messages_sql::exec_messages_batch(conn, &messages, chunk_size);
            if let Ok(count) = res {
                *written = count;
            }
            let _ = reply.send(res);
        }
        WriteCommand::AckOptimisticMessage {
            conversation_id: c,
            client_msg_id: cli,
            server_msg_id: srv,
            timeline_epoch: ep,
            seq_id: seq,
            reply,
        } => {
            reply_one(
                messages_sql::ack_optimistic_message(conn, &c, &cli, &srv, ep, seq),
                reply,
                written,
            );
        }
        WriteCommand::EditMessage {
            conversation_id: c,
            server_msg_id: srv,
            new_body_text: body,
            edited_at_ms: ts,
            new_metadata_json: meta,
            reply,
        } => {
            let r =
                messages_sql::edit_message(conn, &c, &srv, body.as_deref(), ts, meta.as_deref());
            reply_one(r, reply, written);
        }
        WriteCommand::RevokeMessage {
            conversation_id: c,
            server_msg_id: srv,
            revoked_at_ms: ts,
            reply,
        } => {
            reply_one(
                messages_sql::revoke_message(conn, &c, &srv, ts),
                reply,
                written,
            );
        }
        other => dispatch_outbox_command(conn, other, written),
    }
}

fn dispatch_outbox_command(conn: &mut Connection, cmd: WriteCommand, written: &mut usize) {
    match cmd {
        WriteCommand::InsertTimelineMarker { marker, reply } => {
            let res = messages_sql::insert_timeline_marker(conn, &marker);
            if matches!(res, Ok(true)) {
                *written = 1;
            }
            let _ = reply.send(res);
        }
        WriteCommand::EnqueueOutbox { item, reply } => {
            reply_one(messages_sql::enqueue_outbox(conn, &item), reply, written);
        }
        WriteCommand::UpdateOutboxState {
            client_msg_id: cli,
            status: st,
            attempt_count: cnt,
            next_retry_at_ms: next,
            last_error_code: err,
            reply,
        } => {
            let r = messages_sql::update_outbox_state(conn, &cli, &st, cnt, next, err.as_deref());
            reply_one(r, reply, written);
        }
        WriteCommand::DeleteOutboxItem {
            client_msg_id,
            reply,
        } => {
            reply_one(
                messages_sql::delete_outbox_item(conn, &client_msg_id),
                reply,
                written,
            );
        }
        WriteCommand::BindUploadedMediaToOutbox {
            conversation_id: c,
            client_msg_id: cli,
            media_id: mid,
            metadata_json: meta,
            payload_blob: blob,
            reply,
        } => {
            let r = messages_sql::bind_uploaded_media_to_outbox(conn, &c, &cli, &mid, &meta, &blob);
            reply_one(r, reply, written);
        }
        other => dispatch_cancel_and_cache(conn, other, written),
    }
}

fn dispatch_cancel_and_cache(conn: &mut Connection, cmd: WriteCommand, written: &mut usize) {
    match cmd {
        WriteCommand::CancelPendingOutboxMessage {
            client_msg_id: cli,
            current_user_id: uid,
            payload_type_filter: flt,
            reply,
        } => {
            let r = messages_sql::cancel_pending_outbox_message(
                conn,
                &cli,
                uid.as_deref(),
                flt.as_deref(),
            );
            reply_one(r, reply, written);
        }
        WriteCommand::CancelPendingOutboxMessageSync {
            client_msg_id: cli,
            current_user_id: uid,
            payload_type_filter: flt,
            reply,
        } => {
            let res = messages_sql::cancel_pending_outbox_message(
                conn,
                &cli,
                uid.as_deref(),
                flt.as_deref(),
            );
            if res.is_ok() {
                *written = 1;
            }
            let _ = reply.send(res);
        }
        other => dispatch_cache_and_preview(conn, other, written),
    }
}

fn dispatch_cache_and_preview(conn: &mut Connection, cmd: WriteCommand, written: &mut usize) {
    match cmd {
        WriteCommand::UpsertMediaCache { media, reply } => {
            reply_one(
                conversations_sql::upsert_media_cache(conn, &media),
                reply,
                written,
            );
        }
        WriteCommand::EvictMediaCacheEntries { media_ids, reply } => {
            let res = conversations_sql::evict_media_cache_entries(conn, &media_ids);
            if let Ok(count) = res {
                *written = count;
            }
            let _ = reply.send(res);
        }
        WriteCommand::HealLegacyConversationPreviews {
            current_user_id: uid,
            reply,
        } => {
            let res = maintenance_ops::exec_heal_legacy_previews(conn, uid.as_deref());
            if let Ok(count) = res {
                *written = count;
            }
            let _ = reply.send(res);
        }
        WriteCommand::RefreshConversationPreview {
            conversation_id: c,
            current_user_id: uid,
            reply,
        } => {
            let r = maintenance_ops::exec_refresh_conversation_preview(conn, &c, uid.as_deref());
            reply_one(r, reply, written);
        }
        _ => {}
    }
}
