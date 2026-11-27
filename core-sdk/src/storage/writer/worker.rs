//! Dedicated Single-Writer OS thread loop, command dispatcher, and WAL maintenance.

use rusqlite::Connection;
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, warn};

use crate::storage::StorageError;

use super::commands::{WriteBatchConfig, WriteCommand as Cmd};
use super::{
    conversations_sql as csql, maintenance_ops as mops, messages_sql as msql, outbox_sql as osql,
};

pub(super) fn writer_thread_loop(
    mut conn: Connection,
    mut rx: mpsc::Receiver<Cmd>,
    config: WriteBatchConfig,
) {
    let chunk_size = config.normalized_chunk_size();
    let auto_cp_threshold = config.auto_checkpoint_writes.max(1);
    let mut writes_since_cp: usize = 0;

    while let Some(cmd) = rx.blocking_recv() {
        if let Cmd::Shutdown { reply } = cmd {
            let res = mops::exec_wal_checkpoint(&conn, "PASSIVE").map(|_| ());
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
            &mut writes_since_cp,
        );
        if stop {
            break;
        }
        writes_since_cp = writes_since_cp.saturating_add(written_rows);
        if writes_since_cp >= auto_cp_threshold {
            run_auto_passive_checkpoint(&conn);
            writes_since_cp = 0;
        }
    }
}

fn run_auto_passive_checkpoint(conn: &Connection) {
    match mops::exec_wal_checkpoint(conn, "PASSIVE") {
        Ok(stats) => debug!(
            target: "core_sdk::storage::writer",
            busy = stats.busy,
            log_pages = stats.log_pages,
            checkpointed_pages = stats.checkpointed_pages,
            "auto wal_checkpoint(PASSIVE) completed"
        ),
        Err(err) => log_auto_checkpoint_err(&err),
    }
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
    cmd: Cmd,
    chunk_size: usize,
    written: &mut usize,
    writes_since_cp: &mut usize,
) -> bool {
    match cmd {
        Cmd::CheckpointPassive { reply } => {
            let res = mops::exec_wal_checkpoint(conn, "PASSIVE");
            if res.is_ok() {
                *writes_since_cp = 0;
            }
            let _ = reply.send(res);
            false
        }
        Cmd::RunIdleMaintenance {
            vacuum_pages,
            reply,
        } => {
            let res = mops::exec_idle_maintenance(conn, vacuum_pages);
            if res.is_ok() {
                *writes_since_cp = 0;
            }
            let _ = reply.send(res);
            false
        }
        Cmd::RunIncrementalVacuumStep {
            pages,
            run_checkpoint,
            reply,
        } => {
            let res = mops::exec_incremental_vacuum_step(conn, pages, run_checkpoint);
            if res.is_ok() && run_checkpoint {
                *writes_since_cp = 0;
            }
            let _ = reply.send(res);
            false
        }
        Cmd::Shutdown { reply } => {
            let _ = reply.send(mops::exec_wal_checkpoint(conn, "PASSIVE").map(|_| ()));
            true
        }
        other => {
            dispatch_meta_and_conv(conn, other, chunk_size, written);
            false
        }
    }
}

fn dispatch_meta_and_conv(conn: &mut Connection, cmd: Cmd, chunk: usize, written: &mut usize) {
    match cmd {
        Cmd::SetLocalMeta { key, value, reply } => {
            reply_one(csql::set_local_meta(conn, &key, &value), reply, written);
        }
        Cmd::DeleteLocalMeta { key, reply } => {
            reply_one(csql::delete_local_meta(conn, &key), reply, written);
        }
        Cmd::UpsertUserCache { user, reply } => {
            reply_one(csql::upsert_user_cache(conn, &user), reply, written);
        }
        Cmd::UpsertConversation { conv, reply } => {
            reply_one(csql::upsert_conversation(conn, &conv), reply, written);
        }
        Cmd::DeleteConversation {
            conversation_id: c,
            reply,
        } => reply_one(csql::delete_conversation(conn, &c), reply, written),
        Cmd::UpsertConversationMember { member, reply } => {
            reply_one(
                csql::upsert_conversation_member(conn, &member),
                reply,
                written,
            );
        }
        Cmd::RemoveConversationMember {
            conversation_id: c,
            user_id: u,
            reply,
        } => reply_one(
            csql::remove_conversation_member(conn, &c, &u),
            reply,
            written,
        ),
        Cmd::UpsertSyncState { state, reply } => {
            reply_one(csql::upsert_sync_state(conn, &state), reply, written);
        }
        other => dispatch_message_command(conn, other, chunk, written),
    }
}

fn dispatch_message_command(conn: &mut Connection, cmd: Cmd, chunk: usize, written: &mut usize) {
    match cmd {
        Cmd::InsertMessage { msg, reply } => {
            reply_one(msql::insert_message(conn, &msg), reply, written);
        }
        Cmd::UpsertMessagesBatch { messages, reply } => {
            let res = msql::exec_messages_batch(conn, &messages, chunk);
            if let Ok(count) = res {
                *written = count;
            }
            let _ = reply.send(res);
        }
        Cmd::AckOptimisticMessage {
            conversation_id: c,
            client_msg_id: cli,
            server_msg_id: srv,
            timeline_epoch: ep,
            seq_id: seq,
            reply,
        } => reply_one(
            msql::ack_optimistic_message(conn, &c, &cli, &srv, ep, seq),
            reply,
            written,
        ),
        Cmd::EditMessage {
            conversation_id: c,
            server_msg_id: srv,
            new_body_text: body,
            edited_at_ms: ts,
            new_metadata_json: meta,
            reply,
        } => reply_one(
            msql::edit_message(conn, &c, &srv, body.as_deref(), ts, meta.as_deref()),
            reply,
            written,
        ),
        Cmd::RevokeMessage {
            conversation_id: c,
            server_msg_id: srv,
            revoked_at_ms: ts,
            reply,
        } => reply_one(msql::revoke_message(conn, &c, &srv, ts), reply, written),
        other => dispatch_outbox_and_cache(conn, other, written),
    }
}

fn dispatch_outbox_and_cache(conn: &mut Connection, cmd: Cmd, written: &mut usize) {
    match cmd {
        Cmd::InsertTimelineMarker { marker, reply } => {
            let res = msql::insert_timeline_marker(conn, &marker);
            if matches!(res, Ok(true)) {
                *written = 1;
            }
            let _ = reply.send(res);
        }
        Cmd::EnqueueOutbox { item, reply } => {
            reply_one(osql::enqueue_outbox(conn, &item), reply, written);
        }
        Cmd::UpdateOutboxState {
            client_msg_id: cli,
            status: st,
            attempt_count: cnt,
            next_retry_at_ms: next,
            last_error_code: err,
            reply,
        } => reply_one(
            osql::update_outbox_state(conn, &cli, &st, cnt, next, err.as_deref()),
            reply,
            written,
        ),
        Cmd::DeleteOutboxItem {
            client_msg_id: cli,
            reply,
        } => reply_one(osql::delete_outbox_item(conn, &cli), reply, written),
        Cmd::BindUploadedMediaToOutbox {
            conversation_id: c,
            client_msg_id: cli,
            media_id: mid,
            metadata_json: meta,
            payload_blob: blob,
            reply,
        } => reply_one(
            osql::bind_uploaded_media_to_outbox(conn, &c, &cli, &mid, &meta, &blob),
            reply,
            written,
        ),
        other => dispatch_cancel_and_cache(conn, other, written),
    }
}

fn dispatch_cancel_and_cache(conn: &mut Connection, cmd: Cmd, written: &mut usize) {
    match cmd {
        Cmd::CancelPendingOutboxMessage {
            client_msg_id: cli,
            current_user_id: uid,
            payload_type_filter: flt,
            reply,
        } => reply_one(
            osql::cancel_pending_outbox_message(conn, &cli, uid.as_deref(), flt.as_deref()),
            reply,
            written,
        ),
        Cmd::CancelPendingOutboxMessageSync {
            client_msg_id: cli,
            current_user_id: uid,
            payload_type_filter: flt,
            reply,
        } => {
            let res =
                osql::cancel_pending_outbox_message(conn, &cli, uid.as_deref(), flt.as_deref());
            if res.is_ok() {
                *written = 1;
            }
            let _ = reply.send(res);
        }
        Cmd::UpsertMediaCache { media, reply } => {
            reply_one(csql::upsert_media_cache(conn, &media), reply, written);
        }
        Cmd::EvictMediaCacheEntries { media_ids, reply } => {
            let res = csql::evict_media_cache_entries(conn, &media_ids);
            if let Ok(count) = res {
                *written = count;
            }
            let _ = reply.send(res);
        }
        Cmd::DeleteMediaCacheEntry { media_id, reply } => {
            reply_one(
                csql::delete_media_cache_entry(conn, &media_id),
                reply,
                written,
            );
        }
        other => dispatch_preview_command(conn, other, written),
    }
}

fn dispatch_preview_command(conn: &mut Connection, cmd: Cmd, written: &mut usize) {
    match cmd {
        Cmd::HealLegacyConversationPreviews {
            current_user_id: uid,
            reply,
        } => {
            let res = mops::exec_heal_legacy_previews(conn, uid.as_deref());
            if let Ok(count) = res {
                *written = count;
            }
            let _ = reply.send(res);
        }
        Cmd::RefreshConversationPreview {
            conversation_id: c,
            current_user_id: uid,
            reply,
        } => reply_one(
            mops::exec_refresh_conversation_preview(conn, &c, uid.as_deref()),
            reply,
            written,
        ),
        _ => {}
    }
}
