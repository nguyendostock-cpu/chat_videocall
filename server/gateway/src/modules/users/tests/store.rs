//! In-memory mock repository for `modules::users` unit tests.

use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::error::AppError;

use super::super::{
    DeleteAccountOutcome, DeleteAccountParams, RevokedUserDevice, UserProfileDto,
    UserSearchItemDto, UsersRepository, select_group_successor,
};

#[derive(Debug, Clone)]
pub(super) struct MockGroupState {
    pub(super) members: Vec<(Uuid, String, DateTime<Utc>)>,
}

#[derive(Debug, Default)]
pub(super) struct MockUsersStore {
    pub(super) users: Vec<UserProfileDto>,
    pub(super) password_hashes: HashMap<Uuid, String>,
    pub(super) deleted_users: HashSet<Uuid>,
    pub(super) devices: HashMap<Uuid, Vec<(Uuid, u32, bool)>>,
    pub(super) groups: HashMap<Uuid, MockGroupState>,
    pub(super) blocked_pairs: HashSet<(Uuid, Uuid)>,
}

#[derive(Debug, Default)]
pub(super) struct MockUsersRepo {
    pub(super) store: Mutex<MockUsersStore>,
}

#[async_trait]
impl UsersRepository for MockUsersRepo {
    async fn get_me(&self, user_id: Uuid) -> Result<Option<UserProfileDto>, AppError> {
        let g = self.store.lock().await;
        if g.deleted_users.contains(&user_id) {
            return Ok(None);
        }
        Ok(g.users.iter().find(|u| u.id == user_id).cloned())
    }

    async fn update_me(
        &self,
        user_id: Uuid,
        display_name: Option<&str>,
        avatar_media_id: Option<Uuid>,
    ) -> Result<Option<UserProfileDto>, AppError> {
        let mut g = self.store.lock().await;
        if g.deleted_users.contains(&user_id) {
            return Ok(None);
        }
        let found = g.users.iter_mut().find(|u| u.id == user_id);
        let Some(user) = found else {
            return Ok(None);
        };
        if let Some(name) = display_name {
            user.display_name = name.to_owned();
        }
        if let Some(avatar) = avatar_media_id {
            user.avatar_media_id = Some(avatar);
        }
        Ok(Some(user.clone()))
    }

    async fn search_users(
        &self,
        searcher_id: Uuid,
        escaped_like_pattern: &str,
        limit: i64,
    ) -> Result<Vec<UserSearchItemDto>, AppError> {
        let g = self.store.lock().await;
        let needle = escaped_like_pattern.trim_matches('%').replace('\\', "");
        let max_items = usize::try_from(limit).unwrap_or(20);
        Ok(g.users
            .iter()
            .filter(|u| u.id != searcher_id && !g.deleted_users.contains(&u.id))
            .filter(|u| {
                !g.blocked_pairs.contains(&(u.id, searcher_id))
                    && !g.blocked_pairs.contains(&(searcher_id, u.id))
            })
            .filter(|u| u.username.to_ascii_lowercase().contains(&needle))
            .take(max_items)
            .map(|u| UserSearchItemDto {
                id: u.id,
                username: u.username.clone(),
                display_name: u.display_name.clone(),
                avatar_media_id: u.avatar_media_id,
            })
            .collect())
    }

    async fn get_password_hash(&self, user_id: Uuid) -> Result<Option<String>, AppError> {
        let g = self.store.lock().await;
        if g.deleted_users.contains(&user_id) {
            return Ok(None);
        }
        Ok(g.password_hashes.get(&user_id).cloned())
    }

    async fn delete_account_and_revoke(
        &self,
        params: DeleteAccountParams,
    ) -> Result<Option<DeleteAccountOutcome>, AppError> {
        let mut g = self.store.lock().await;
        if g.deleted_users.contains(&params.user_id) {
            return Ok(None);
        }
        let Some(user) = g.users.iter_mut().find(|u| u.id == params.user_id) else {
            return Ok(None);
        };
        user.username = params.anonymized_username;
        user.email = params.anonymized_email;
        user.display_name = "Deleted User".to_owned();
        user.avatar_media_id = None;
        g.password_hashes
            .insert(params.user_id, "!DELETED!".to_owned());
        g.deleted_users.insert(params.user_id);

        let mut transferred_group_count = 0_usize;
        for grp in g.groups.values_mut() {
            let is_owner = grp
                .members
                .iter()
                .any(|(uid, role, _)| *uid == params.user_id && role == "OWNER");
            if is_owner {
                let snapshot: Vec<(Uuid, &str, DateTime<Utc>)> = grp
                    .members
                    .iter()
                    .map(|(uid, r, ts)| (*uid, r.as_str(), *ts))
                    .collect();
                if let Some(succ) = select_group_successor(params.user_id, &snapshot)
                    && let Some(m) = grp.members.iter_mut().find(|(uid, _, _)| *uid == succ)
                {
                    m.1 = "OWNER".to_owned();
                    transferred_group_count += 1;
                }
            }
            grp.members.retain(|(uid, _, _)| *uid != params.user_id);
        }

        let mut revoked_devices = Vec::new();
        if let Some(devs) = g.devices.get_mut(&params.user_id) {
            for (did, sver, has_push) in devs.iter_mut() {
                revoked_devices.push(RevokedUserDevice {
                    device_id: *did,
                    revoked_session_ver: *sver,
                });
                *sver += 1;
                *has_push = false;
            }
        }
        Ok(Some(DeleteAccountOutcome {
            revoked_devices,
            transferred_group_count,
        }))
    }
}
