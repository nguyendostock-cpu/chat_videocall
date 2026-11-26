//! Background server conversation list synchronization and peer metadata hydration.

use std::sync::Arc;

use chrono::Utc;
use tracing::debug;

use crate::storage::{ConversationMemberRow, ConversationRow, UserCacheRecord};
use crate::transport::{ConversationDetailResponse, ConversationMemberResponse};

use super::dto::{CoreEvent, NetworkStatus};
use super::dto_chat::MemberRoleDto;
use super::error::CoreError;
use super::mappers::{map_conversation_row, merge_remote_summary_row};
use super::runtime::{CoreRuntime, publish_event};

const REMOTE_SYNC_COOLDOWN_MS: i64 = 3_000;
const MAX_REMOTE_CONV_PAGES: usize = 5;
const REMOTE_CONV_PAGE_LIMIT: u32 = 100;

struct HydrationGuard {
    runtime: Arc<CoreRuntime>,
    conv_id: String,
}

impl Drop for HydrationGuard {
    fn drop(&mut self) {
        self.runtime.ws_supervisor().finish_hydrating(&self.conv_id);
    }
}

/// Fetches server conversations (`GET /api/v1/conversations`) and merges them into `SQLite`
/// without overwriting local `last_message_preview` or unread state. Returns `true` when at least
/// one new room or newer server sequence ID was discovered.
pub(super) async fn sync_remote_conversations(runtime: &Arc<CoreRuntime>) -> bool {
    if runtime.http().current_access_token().is_none()
        || runtime.network_status() != NetworkStatus::Online
    {
        return false;
    }

    let now_ms = Utc::now().timestamp_millis();
    runtime.ws_supervisor().record_remote_sync_now(now_ms);

    let mut cursor: Option<String> = None;
    let mut needs_ws_sync = false;

    for _ in 0..MAX_REMOTE_CONV_PAGES {
        let Ok(page) = runtime
            .http()
            .list_conversations_remote(cursor.as_deref(), REMOTE_CONV_PAGE_LIMIT)
            .await
        else {
            break;
        };

        for summary in page.conversations {
            let existing = runtime
                .storage()
                .reader()
                .get_conversation(&summary.id)
                .await
                .ok()
                .flatten();
            let sync_state = runtime
                .storage()
                .reader()
                .get_sync_state(&summary.id)
                .await
                .ok()
                .flatten();
            let remote_head = i64::try_from(summary.head_seq_id.unwrap_or(0)).unwrap_or(i64::MAX);
            let local_seq = sync_state.map_or(0, |s| s.local_last_seq);
            if existing.is_none() || remote_head > local_seq {
                needs_ws_sync = true;
            }

            let merged = merge_remote_summary_row(existing.clone(), &summary, None, None, now_ms);
            let changed = conversation_row_changed(existing.as_ref(), &merged);
            if runtime
                .storage()
                .writer()
                .upsert_conversation(merged.clone())
                .await
                .is_ok()
                && changed
            {
                publish_event(CoreEvent::ConversationUpserted {
                    conversation: map_conversation_row(merged),
                });
            }
        }

        if page.next_cursor.is_none() {
            break;
        }
        cursor = page.next_cursor;
    }

    needs_ws_sync
}

/// Persists `GET /api/v1/conversations/{id}` into `SQLite`, caching members & peer title cleanly.
pub(super) async fn persist_conversation_detail(
    runtime: &CoreRuntime,
    resp: &ConversationDetailResponse,
    now_ms: i64,
) -> Result<(), CoreError> {
    let current_uid = runtime.current_user_id();
    let (peer_title, peer_avatar) = if resp.summary.conv_type.eq_ignore_ascii_case("GROUP") {
        (None, None)
    } else {
        resolve_direct_peer_display(resp, current_uid.as_deref())
    };

    let existing = runtime
        .storage()
        .reader()
        .get_conversation(&resp.summary.id)
        .await?;
    let merged = merge_remote_summary_row(
        existing.clone(),
        &resp.summary,
        peer_title.as_deref(),
        peer_avatar.as_deref(),
        now_ms,
    );
    let changed = conversation_row_changed(existing.as_ref(), &merged);
    runtime
        .storage()
        .writer()
        .upsert_conversation(merged.clone())
        .await?;

    for member in &resp.members {
        cache_conversation_member(runtime, &resp.summary.id, member, now_ms).await?;
    }

    if changed {
        publish_event(CoreEvent::ConversationUpserted {
            conversation: map_conversation_row(merged),
        });
    }
    Ok(())
}

/// Returns `true` when `after` differs from `before` on any display or metadata field
/// (ignoring `updated_at_ms`, which advances on every refresh).
#[must_use]
pub(super) fn conversation_row_changed(
    before: Option<&ConversationRow>,
    after: &ConversationRow,
) -> bool {
    let Some(prev) = before else {
        return true;
    };
    let ConversationRow {
        id,
        conv_type,
        title,
        avatar_media_id,
        my_role,
        current_epoch,
        server_head_seq,
        last_read_seq_id,
        unread_count,
        muted_until_ms,
        last_message_preview,
        last_message_at_ms,
        updated_at_ms: _,
    } = prev;

    *id != after.id
        || *conv_type != after.conv_type
        || *title != after.title
        || *avatar_media_id != after.avatar_media_id
        || *my_role != after.my_role
        || *current_epoch != after.current_epoch
        || *server_head_seq != after.server_head_seq
        || *last_read_seq_id != after.last_read_seq_id
        || *unread_count != after.unread_count
        || *muted_until_ms != after.muted_until_ms
        || *last_message_preview != after.last_message_preview
        || *last_message_at_ms != after.last_message_at_ms
}

pub(super) async fn cache_conversation_member(
    runtime: &CoreRuntime,
    conversation_id: &str,
    member: &ConversationMemberResponse,
    now_ms: i64,
) -> Result<(), CoreError> {
    runtime
        .storage()
        .writer()
        .upsert_conversation_member(ConversationMemberRow {
            conversation_id: conversation_id.to_owned(),
            user_id: member.user_id.clone(),
            role: MemberRoleDto::from_wire_str(&member.role)
                .as_wire_str()
                .to_owned(),
            joined_at_ms: now_ms,
        })
        .await?;

    let existing_blocked = runtime
        .storage()
        .reader()
        .get_user_cache(&member.user_id)
        .await?
        .is_some_and(|cached| cached.is_blocked);
    let username = member
        .username
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&member.user_id)
        .to_owned();
    let display_name = member
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| username.clone(), ToOwned::to_owned);
    let _ = runtime
        .storage()
        .writer()
        .upsert_user_cache(UserCacheRecord {
            id: member.user_id.clone(),
            username,
            display_name,
            avatar_media_id: member.avatar_media_id.clone(),
            is_blocked: existing_blocked,
            updated_at_ms: now_ms,
        })
        .await;
    Ok(())
}

/// Fetches and persists server metadata for a single conversation ID.
pub(super) async fn hydrate_conversation_metadata(
    runtime: &Arc<CoreRuntime>,
    conv_id: &str,
) -> bool {
    if conv_id.trim().is_empty()
        || runtime.http().current_access_token().is_none()
        || runtime.network_status() != NetworkStatus::Online
    {
        return false;
    }
    let Ok(resp) = runtime.http().get_conversation_details(conv_id).await else {
        debug!(
            target: "core_sdk::api::conversation_sync",
            conversation_id = %conv_id,
            "deferred conversation metadata hydration"
        );
        return false;
    };
    let now_ms = Utc::now().timestamp_millis();
    persist_conversation_detail(runtime, &resp, now_ms)
        .await
        .is_ok()
}

/// Spawns single-flight background metadata hydration if `conv_id` is missing a display title.
pub(super) fn spawn_hydrate_if_title_missing(runtime: &Arc<CoreRuntime>, conv_id: String) {
    if conv_id.trim().is_empty()
        || runtime.http().current_access_token().is_none()
        || runtime.network_status() != NetworkStatus::Online
        || !runtime.ws_supervisor().try_begin_hydrating(&conv_id)
    {
        return;
    }

    let rt = Arc::clone(runtime);
    tokio::spawn(async move {
        let _guard = HydrationGuard {
            runtime: Arc::clone(&rt),
            conv_id: conv_id.clone(),
        };
        let needs_hydration = rt
            .storage()
            .reader()
            .get_conversation(&conv_id)
            .await
            .ok()
            .flatten()
            .is_none_or(|row| row.title.as_deref().is_none_or(|t| t.trim().is_empty()));
        if needs_hydration {
            let _ = hydrate_conversation_metadata(&rt, &conv_id).await;
        }
    });
}

/// Throttled non-blocking refresh of server conversations (used on list reads / pull-to-refresh).
pub(super) fn spawn_throttled_remote_sync(runtime: &Arc<CoreRuntime>) {
    if runtime.http().current_access_token().is_none()
        || runtime.network_status() != NetworkStatus::Online
    {
        return;
    }
    let now_ms = Utc::now().timestamp_millis();
    if !runtime
        .ws_supervisor()
        .try_claim_remote_sync(now_ms, REMOTE_SYNC_COOLDOWN_MS)
    {
        return;
    }

    let rt = Arc::clone(runtime);
    tokio::spawn(async move {
        let needs_ws_sync = sync_remote_conversations(&rt).await;
        if needs_ws_sync && let Some(ws) = rt.current_ws().await {
            let sync_now = Utc::now().timestamp_millis();
            let _ = rt.sync().sync_all(&ws, sync_now).await;
        }
    });
}

fn resolve_direct_peer_display(
    resp: &ConversationDetailResponse,
    current_uid: Option<&str>,
) -> (Option<String>, Option<String>) {
    let peer = resp
        .members
        .iter()
        .find(|m| current_uid.is_none_or(|me| m.user_id != me))
        .or_else(|| resp.members.first());
    let Some(peer) = peer else {
        return (None, None);
    };
    let name = peer
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            peer.username
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(ToOwned::to_owned);
    (name, peer.avatar_media_id.clone())
}
