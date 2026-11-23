//! Media garbage collection phases (orphan cleanup, TTL expiration, and `LocalFsStorage` early eviction).

use chrono::{DateTime, Utc};
use uuid::Uuid;

use chat_common::error::AppError;
use chat_common::storage::StorageBackendKind;

use super::domain::{
    GcCycleReport, MAX_BATCH_ITERATIONS_PER_CYCLE, MEDIA_GC_BATCH_SIZE, ORPHAN_MEDIA_GRACE_HOURS,
};
use super::repo::{MediaGcCandidate, TtlGcStore};
use super::runner::TtlGcRunner;

impl<S: TtlGcStore> TtlGcRunner<S> {
    pub(super) async fn cleanup_media(
        &self,
        now: DateTime<Utc>,
        report: &mut GcCycleReport,
    ) -> Result<(), AppError> {
        report.cleaned_orphan_media = self.cleanup_orphan_media(now).await?;
        report.expired_ttl_media = self.cleanup_expired_ttl_media(now).await?;
        if self.storage.backend_kind() == StorageBackendKind::LocalFs {
            report.early_evicted_media = self.run_early_eviction(now).await?;
        }
        Ok(())
    }

    async fn cleanup_orphan_media(&self, now: DateTime<Utc>) -> Result<u64, AppError> {
        let batch_usize = usize::try_from(MEDIA_GC_BATCH_SIZE).unwrap_or(500);
        let orphan_cutoff = now - chrono::Duration::hours(ORPHAN_MEDIA_GRACE_HOURS);
        let mut total: u64 = 0;
        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            let batch = self
                .store
                .select_orphan_media_batch(orphan_cutoff, MEDIA_GC_BATCH_SIZE)
                .await?;
            if batch.is_empty() {
                break;
            }
            total = total.saturating_add(self.delete_and_expire_media(&batch, true, now).await?);
            if batch.len() < batch_usize {
                break;
            }
            self.pause(self.options.media_batch_pause).await;
        }
        Ok(total)
    }

    async fn cleanup_expired_ttl_media(&self, now: DateTime<Utc>) -> Result<u64, AppError> {
        let batch_usize = usize::try_from(MEDIA_GC_BATCH_SIZE).unwrap_or(500);
        // S3/R2 Lifecycle handles physical deletion on `msg/`; LocalFs deletes physically here.
        let delete_physical = self.storage.backend_kind() == StorageBackendKind::LocalFs;
        let mut total: u64 = 0;
        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            let batch = self
                .store
                .select_expired_message_media_batch(now, MEDIA_GC_BATCH_SIZE)
                .await?;
            if batch.is_empty() {
                break;
            }
            total = total.saturating_add(
                self.delete_and_expire_media(&batch, delete_physical, now)
                    .await?,
            );
            if batch.len() < batch_usize {
                break;
            }
            self.pause(self.options.media_batch_pause).await;
        }
        Ok(total)
    }

    async fn run_early_eviction(&self, now: DateTime<Utc>) -> Result<u64, AppError> {
        let mut usage_pct = self.disk_probe.media_disk_usage_pct()?;
        metrics::gauge!("media_disk_usage_pct").set(usage_pct);
        if usage_pct <= self.options.early_eviction_high_pct {
            return Ok(0);
        }
        let mut total: u64 = 0;
        for _ in 0..MAX_BATCH_ITERATIONS_PER_CYCLE {
            if usage_pct <= self.options.early_eviction_low_pct {
                break;
            }
            let batch = self
                .store
                .select_early_eviction_media_batch(MEDIA_GC_BATCH_SIZE)
                .await?;
            if batch.is_empty() {
                break;
            }
            let evicted = self.delete_and_expire_media(&batch, true, now).await?;
            total = total.saturating_add(evicted);
            metrics::counter!("early_eviction_total").increment(evicted);
            usage_pct = self.disk_probe.media_disk_usage_pct()?;
            metrics::gauge!("media_disk_usage_pct").set(usage_pct);
            self.pause(self.options.media_batch_pause).await;
        }
        Ok(total)
    }

    async fn delete_and_expire_media(
        &self,
        batch: &[MediaGcCandidate],
        delete_physical: bool,
        now: DateTime<Utc>,
    ) -> Result<u64, AppError> {
        if delete_physical {
            let keys: Vec<String> = batch
                .iter()
                .flat_map(MediaGcCandidate::all_object_keys)
                .collect();
            if !keys.is_empty() {
                self.storage.delete_objects(&keys).await?;
            }
        }
        let ids: Vec<Uuid> = batch.iter().map(|item| item.id).collect();
        self.store.mark_media_expired_batch(&ids, now).await
    }
}
