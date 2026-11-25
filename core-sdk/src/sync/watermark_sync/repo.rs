//! `SQLite` state persistence & watermark lookup queries for [`WatermarkSyncEngine`].

use std::collections::{BTreeMap, HashMap};

use chat_proto::v1 as proto;
use rusqlite::{OptionalExtension as _, params};

use crate::storage::{ConversationRow, SyncStateRow};
use crate::transport::{SdkEvent, TimelineMarkerKind, TransportError};

use super::WatermarkSyncEngine;
use super::domain::{MAX_ROOMS_PER_WATERMARK_FRAME, build_timeline_marker_record};

pub(super) struct LatestRoomMessageRow {
    pub(super) msg_type: String,
    pub(super) body_text: Option<String>,
    pub(super) revoked_at_ms: Option<i64>,
    pub(super) created_at_ms: i64,
}

const SQL_GET_LATEST_ROOM_MESSAGE: &str = r"
SELECT msg_type, body_text, revoked_at_ms, created_at_ms
FROM messages
WHERE conversation_id = ?1
  AND msg_type NOT IN ('SYSTEM_SYNC_GAP', 'SYSTEM_EPOCH_RESET')
ORDER BY timeline_epoch DESC, seq_id DESC, local_rowid DESC
LIMIT 1
";

const SQL_LOAD_CONVERSATION_EPOCHS: &str =
    "SELECT id, current_epoch FROM conversations ORDER BY id ASC LIMIT ?1";

const SQL_LOAD_SYNC_STATES: &str =
    "SELECT conversation_id, timeline_epoch, local_last_seq FROM sync_state";

const SQL_LOOKUP_CLIENT_ID_BY_SERVER_ID: &str =
    "SELECT client_msg_id FROM messages WHERE conversation_id = ?1 AND server_msg_id = ?2";

impl WatermarkSyncEngine {
    pub(super) async fn insert_idempotent_marker(
        &self,
        conversation_id: &str,
        timeline_epoch: u32,
        seq_id: u64,
        kind: TimelineMarkerKind,
        now_ms: i64,
    ) -> Result<bool, TransportError> {
        let record =
            build_timeline_marker_record(conversation_id, timeline_epoch, seq_id, kind, now_ms);
        let inserted = self.storage.writer().insert_timeline_marker(record).await?;
        Ok(inserted)
    }

    pub(super) async fn update_room_sync_and_header(
        &self,
        status: &proto::RoomSyncStatus,
        local_last_seq: u64,
        sync_status: &str,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        self.storage
            .writer()
            .upsert_sync_state(SyncStateRow {
                conversation_id: status.conversation_id.clone(),
                timeline_epoch: i64::from(status.server_epoch),
                local_last_seq: i64::try_from(local_last_seq).unwrap_or(i64::MAX),
                gap_fill_from_seq: None,
                gap_fill_to_seq: None,
                sync_status: sync_status.to_owned(),
                last_synced_at_ms: now_ms,
            })
            .await?;

        if let Some(mut conv) = self.get_conversation_row(&status.conversation_id).await? {
            conv.current_epoch = i64::from(status.server_epoch);
            conv.server_head_seq = i64::try_from(status.server_head_seq).unwrap_or(i64::MAX);
            conv.last_read_seq_id = i64::try_from(status.last_read_seq_id).unwrap_or(i64::MAX);
            conv.unread_count = i64::from(status.unread_count);
            self.refresh_preview_from_latest_stored(&mut conv).await?;
            conv.updated_at_ms = now_ms;
            self.storage.writer().upsert_conversation(conv).await?;
            self.emit_event(SdkEvent::ConversationUpserted {
                conversation_id: status.conversation_id.clone(),
            });
        }
        Ok(())
    }

    /// Ensures a server-discovered conversation exists locally and notifies UI if newly inserted.
    pub async fn ensure_discovered_conversation(
        &self,
        conversation_id: &str,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        if self.get_conversation_row(conversation_id).await?.is_some() {
            return Ok(());
        }
        self.ensure_conversation_exists(conversation_id, 1, now_ms)
            .await?;
        self.emit_event(SdkEvent::ConversationUpserted {
            conversation_id: conversation_id.to_owned(),
        });
        Ok(())
    }

    pub(super) async fn ensure_conversation_exists(
        &self,
        conversation_id: &str,
        epoch: u32,
        now_ms: i64,
    ) -> Result<(), TransportError> {
        if self.get_conversation_row(conversation_id).await?.is_some() {
            return Ok(());
        }
        self.storage
            .writer()
            .upsert_conversation(ConversationRow {
                id: conversation_id.to_owned(),
                conv_type: "DIRECT".to_owned(),
                title: None,
                avatar_media_id: None,
                my_role: "MEMBER".to_owned(),
                current_epoch: i64::from(epoch.max(1)),
                server_head_seq: 0,
                last_read_seq_id: 0,
                unread_count: 0,
                muted_until_ms: None,
                last_message_preview: None,
                last_message_at_ms: Some(now_ms),
                updated_at_ms: now_ms,
            })
            .await?;
        Ok(())
    }

    pub(super) async fn get_conversation_row(
        &self,
        conversation_id: &str,
    ) -> Result<Option<ConversationRow>, TransportError> {
        let row = self
            .storage
            .reader()
            .get_conversation(conversation_id)
            .await?;
        Ok(row)
    }

    pub(super) async fn get_latest_room_message_row(
        &self,
        conversation_id: &str,
    ) -> Result<Option<LatestRoomMessageRow>, TransportError> {
        let conv_id = conversation_id.to_owned();
        let row = self
            .storage
            .reader()
            .execute(move |conn| {
                let res = conn
                    .query_row(SQL_GET_LATEST_ROOM_MESSAGE, params![conv_id], |r| {
                        Ok(LatestRoomMessageRow {
                            msg_type: r.get(0)?,
                            body_text: r.get(1)?,
                            revoked_at_ms: r.get(2)?,
                            created_at_ms: r.get(3)?,
                        })
                    })
                    .optional()?;
                Ok(res)
            })
            .await?;
        Ok(row)
    }

    pub(super) async fn load_all_room_watermarks(
        &self,
    ) -> Result<Vec<proto::RoomWatermark>, TransportError> {
        let rooms = self
            .storage
            .reader()
            .execute(move |conn| {
                let mut map: BTreeMap<String, (u32, u64)> = BTreeMap::new();
                load_conversation_epochs(conn, &mut map)?;
                overlay_sync_states(conn, &mut map)?;
                Ok(map
                    .into_iter()
                    .take(MAX_ROOMS_PER_WATERMARK_FRAME)
                    .map(
                        |(conversation_id, (client_epoch, local_last_seq))| proto::RoomWatermark {
                            conversation_id,
                            client_epoch,
                            local_last_seq,
                        },
                    )
                    .collect())
            })
            .await?;
        Ok(rooms)
    }

    pub(super) async fn lookup_existing_client_ids_by_server_id(
        &self,
        conversation_id: &str,
        items: &[proto::MessageItem],
    ) -> Result<HashMap<String, String>, TransportError> {
        let server_ids: Vec<String> = items
            .iter()
            .filter(|m| !m.server_msg_id.is_empty())
            .map(|m| m.server_msg_id.clone())
            .collect();
        if server_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let conv_id = conversation_id.to_owned();
        let map = self
            .storage
            .reader()
            .execute(move |conn| {
                let mut out = HashMap::new();
                let mut stmt = conn.prepare_cached(SQL_LOOKUP_CLIENT_ID_BY_SERVER_ID)?;
                for srv_id in server_ids {
                    if let Some(cli_id) = stmt
                        .query_row(params![conv_id, srv_id], |r| r.get::<_, String>(0))
                        .optional()?
                    {
                        out.insert(srv_id, cli_id);
                    }
                }
                Ok(out)
            })
            .await?;
        Ok(map)
    }

    pub(super) async fn read_u64_meta(&self, key: &str) -> Result<u64, TransportError> {
        let raw = self.storage.reader().get_local_meta(key).await?;
        Ok(raw.and_then(|s| s.parse::<u64>().ok()).unwrap_or(0))
    }

    pub(super) async fn read_i64_meta(&self, key: &str) -> Result<i64, TransportError> {
        let raw = self.storage.reader().get_local_meta(key).await?;
        Ok(raw.and_then(|s| s.parse::<i64>().ok()).unwrap_or(0))
    }
}

fn load_conversation_epochs(
    conn: &rusqlite::Connection,
    map: &mut BTreeMap<String, (u32, u64)>,
) -> Result<(), crate::storage::StorageError> {
    let mut stmt = conn.prepare_cached(SQL_LOAD_CONVERSATION_EPOCHS)?;
    let lim = i64::try_from(MAX_ROOMS_PER_WATERMARK_FRAME).unwrap_or(500);
    for item in stmt.query_map(params![lim], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })? {
        let (id, epoch) = item?;
        map.insert(id, (u32::try_from(epoch.max(1)).unwrap_or(1), 0));
    }
    Ok(())
}

fn overlay_sync_states(
    conn: &rusqlite::Connection,
    map: &mut BTreeMap<String, (u32, u64)>,
) -> Result<(), crate::storage::StorageError> {
    let mut stmt = conn.prepare_cached(SQL_LOAD_SYNC_STATES)?;
    let iter = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    for item in iter {
        let (id, epoch, seq) = item?;
        map.insert(
            id,
            (
                u32::try_from(epoch.max(1)).unwrap_or(1),
                u64::try_from(seq.max(0)).unwrap_or(0),
            ),
        );
    }
    Ok(())
}
