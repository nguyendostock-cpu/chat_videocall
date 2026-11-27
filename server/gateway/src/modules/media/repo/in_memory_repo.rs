//! Deterministic thread-safe in-memory [`super::MediaRepository`] for unit tests.

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use tokio::sync::Mutex;
use uuid::Uuid;

use chat_common::config::MAX_DAILY_MEDIA_QUOTA_BYTES;
use chat_common::error::AppError;

use super::super::types::{MediaObjectRecord, NewMediaObject};
use super::MediaRepository;

#[derive(Debug, Default)]
struct InMemoryMediaInner {
    members: HashMap<(Uuid, Uuid), String>,
    quotas: HashMap<(Uuid, NaiveDate), u64>,
    objects: HashMap<Uuid, MediaObjectRecord>,
    idempotency_index: HashMap<(Uuid, String), Uuid>,
    fail_next_insert: bool,
}

/// Deterministic thread-safe in-memory [`MediaRepository`] supporting concurrent quota race tests.
#[derive(Debug, Default)]
pub struct InMemoryMediaRepository {
    inner: Mutex<InMemoryMediaInner>,
}

impl InMemoryMediaRepository {
    /// Creates an empty in-memory media repository.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `(conversation_id, user_id)` with RBAC role (`OWNER`/`ADMIN`/`MEMBER`).
    pub async fn add_member(&self, conversation_id: Uuid, user_id: Uuid, role: &str) {
        self.inner
            .lock()
            .await
            .members
            .insert((conversation_id, user_id), role.to_owned());
    }

    /// Returns the currently reserved daily quota bytes for `(user_id, quota_date)`.
    pub async fn quota_used(&self, user_id: Uuid, quota_date: NaiveDate) -> u64 {
        self.inner
            .lock()
            .await
            .quotas
            .get(&(user_id, quota_date))
            .copied()
            .unwrap_or(0)
    }

    /// Injects a transient DB 5xx failure on the next `insert_media_object` call (for refund tests).
    pub async fn fail_next_insert(&self) {
        self.inner.lock().await.fail_next_insert = true;
    }

    /// Forces a media object's status in tests (e.g. `EXPIRED` or `REVOKED`).
    pub async fn set_status(&self, media_id: Uuid, status: &str) {
        if let Some(obj) = self.inner.lock().await.objects.get_mut(&media_id) {
            status.clone_into(&mut obj.status);
        }
    }
}

#[async_trait]
impl MediaRepository for InMemoryMediaRepository {
    async fn member_role(
        &self,
        conversation_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<String>, AppError> {
        Ok(self
            .inner
            .lock()
            .await
            .members
            .get(&(conversation_id, user_id))
            .cloned())
    }

    async fn reserve_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        _now: DateTime<Utc>,
    ) -> Result<Option<u64>, AppError> {
        let mut guard = self.inner.lock().await;
        let current = guard
            .quotas
            .get(&(user_id, quota_date))
            .copied()
            .unwrap_or(0);
        let Some(next) = current.checked_add(bytes) else {
            return Ok(None);
        };
        if next > MAX_DAILY_MEDIA_QUOTA_BYTES {
            return Ok(None);
        }
        guard.quotas.insert((user_id, quota_date), next);
        Ok(Some(next))
    }

    async fn refund_daily_quota(
        &self,
        user_id: Uuid,
        quota_date: NaiveDate,
        bytes: u64,
        _now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        if let Some(used) = self
            .inner
            .lock()
            .await
            .quotas
            .get_mut(&(user_id, quota_date))
        {
            *used = used.saturating_sub(bytes);
        }
        Ok(())
    }

    async fn insert_media_object(&self, obj: &NewMediaObject) -> Result<(), AppError> {
        let mut guard = self.inner.lock().await;
        if guard.fail_next_insert {
            guard.fail_next_insert = false;
            return Err(AppError::Storage(Box::new(std::io::Error::other(
                "simulated DB 5xx failure",
            ))));
        }
        if let Some(ref key) = obj.idempotency_key {
            let idx_key = (obj.uploader_id, key.clone());
            if guard.idempotency_index.contains_key(&idx_key) {
                return Err(AppError::Conflict {
                    message: "duplicate media idempotency key".to_owned(),
                });
            }
            guard.idempotency_index.insert(idx_key, obj.id);
        }
        guard.objects.insert(obj.id, record_from_new_object(obj));
        Ok(())
    }

    async fn get_media_object(
        &self,
        media_id: Uuid,
    ) -> Result<Option<MediaObjectRecord>, AppError> {
        Ok(self.inner.lock().await.objects.get(&media_id).cloned())
    }

    async fn find_by_idempotency_key(
        &self,
        uploader_id: Uuid,
        idempotency_key: &str,
    ) -> Result<Option<MediaObjectRecord>, AppError> {
        let guard = self.inner.lock().await;
        let Some(media_id) = guard
            .idempotency_index
            .get(&(uploader_id, idempotency_key.to_owned()))
        else {
            return Ok(None);
        };
        Ok(guard.objects.get(media_id).cloned())
    }

    async fn mark_ready(
        &self,
        media_id: Uuid,
        detected_mime: &str,
        actual_size_bytes: u64,
        now: DateTime<Utc>,
    ) -> Result<(), AppError> {
        if let Some(obj) = self.inner.lock().await.objects.get_mut(&media_id) {
            "READY".clone_into(&mut obj.status);
            obj.detected_mime = Some(detected_mime.to_owned());
            obj.actual_size_bytes = Some(i64::try_from(actual_size_bytes).unwrap_or(0));
            obj.completed_at = Some(now);
        }
        Ok(())
    }

    async fn mark_revoked(&self, media_id: Uuid, _now: DateTime<Utc>) -> Result<(), AppError> {
        if let Some(obj) = self.inner.lock().await.objects.get_mut(&media_id) {
            "REVOKED".clone_into(&mut obj.status);
        }
        Ok(())
    }
}

fn record_from_new_object(obj: &NewMediaObject) -> MediaObjectRecord {
    MediaObjectRecord {
        id: obj.id,
        usage_scope: obj.usage_scope.as_db_str().to_owned(),
        conversation_id: obj.conversation_id,
        uploader_id: obj.uploader_id,
        storage_backend: obj.storage_backend.as_db_str().to_owned(),
        object_key: obj.object_key.clone(),
        thumbnail_object_key: obj.thumbnail_object_key.clone(),
        file_name: obj.file_name.clone(),
        declared_size_bytes: i64::try_from(obj.declared_size_bytes).unwrap_or(0),
        actual_size_bytes: None,
        detected_mime: None,
        sha256_hex: Some(obj.sha256_hex.clone()),
        thumbnail_sha256_hex: obj.thumbnail_sha256_hex.clone(),
        media_kind: obj.media_kind.as_db_str().to_owned(),
        width: obj.width.and_then(|w| i32::try_from(w).ok()),
        height: obj.height.and_then(|h| i32::try_from(h).ok()),
        status: "UPLOADING".to_owned(),
        expires_at: obj.expires_at,
        created_at: obj.created_at,
        completed_at: None,
        idempotency_key: obj.idempotency_key.clone(),
        is_encrypted: obj.is_encrypted,
    }
}
