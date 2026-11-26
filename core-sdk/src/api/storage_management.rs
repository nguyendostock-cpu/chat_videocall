//! Client Storage Management FRB v2 APIs (`S-Phase 1`, Sub-Wave 5.1B):
//! read-only breakdown inspection, consent-gated cleanup, storage policy persistence,
//! host native free-space reporting, and async yielding `incremental_vacuum` loop.
// FRB v2 requires owned parameters at the FFI boundary.
#![allow(clippy::needless_pass_by_value)]

use std::path::{Path, PathBuf};

use chrono::Utc;

use crate::storage::staging_guard::validate_optional_staging_dir;
use crate::storage::storage_breakdown::{
    DEFAULT_MEDIA_CACHE_QUOTA_BYTES, StorageAlertLevel, StorageBreakdown, StorageInspectParams,
    inspect_local_storage_breakdown,
};
use crate::storage::storage_cleanup::{StorageCleanupPlan, execute_local_storage_cleanup};
use crate::storage::{LOW_DISK_THRESHOLD_BYTES, LowDiskPolicy, evict_lru_media_if_low_disk};

use super::dto::MaintenanceReportDto;
use super::dto_phase4::StoragePressureReportDto;
use super::dto_storage::{
    ConversationStorageUsageDto, StorageAlertLevelDto, StorageBreakdownDto, StorageCleanupPlanDto,
    StorageCleanupResultDto, StoragePolicyDto,
};
use super::error::CoreError;
use super::phase4_disk_probe::{
    PROBE_SOURCE_HOST_NATIVE, probe_disk_space_readonly, record_low_storage_eviction_telemetry,
    seed_host_disk_probe,
};
use super::phase4_headroom::measure_db_and_wal_bytes;
use super::phase4_transport_bridge::record_sqlite_health_telemetry;
use super::runtime::{CoreRuntime, get_runtime};
use super::runtime_wipe::remember_staging_dir;

/// `local_meta` key persisting storage cleanup mode (`ASK_BEFORE_FREE` default).
pub(super) const META_STORAGE_CLEANUP_MODE: &str = "storage_cleanup_mode";
/// `local_meta` key persisting soft media cache quota in bytes (`524_288_000` default).
pub(super) const META_MEDIA_CACHE_QUOTA_BYTES: &str = "media_cache_quota_bytes";
/// Default consent-first storage cleanup mode (zero silent auto-evict).
pub(super) const CLEANUP_MODE_ASK_BEFORE_FREE: &str = "ASK_BEFORE_FREE";
/// Opt-in automatic cleanup mode limited strictly to recoverable `< 14d` media.
pub(super) const CLEANUP_MODE_AUTO_RECOVERABLE_14D: &str = "AUTO_CLEAN_RECOVERABLE_UNDER_14D";

const INCREMENTAL_VACUUM_STEP_PAGES: u32 = 512;
const INCREMENTAL_VACUUM_MAX_STEPS: usize = 20;

/// 100% read-only client storage breakdown (`SQLite` + WAL/SHM/.keymeta + freelist + categorized
/// media + per-conversation + `.part`/staging > 1h + 3-tier alert + honest `probe_source`).
pub async fn inspect_storage_breakdown(
    host_available_bytes: Option<u64>,
    staging_dir_path: Option<String>,
) -> Result<StorageBreakdownDto, CoreError> {
    let rt = get_runtime()?;
    let (available_bytes, probe_source) = match host_available_bytes {
        Some(bytes) => {
            seed_host_disk_probe(&rt, bytes);
            rt.phase4()
                .set_storage_pressure_stats(bytes, rt.phase4().last_freed_bytes());
            (bytes, PROBE_SOURCE_HOST_NATIVE)
        }
        None => probe_disk_space_readonly(&rt).await,
    };

    let policy = load_storage_policy(&rt).await?;
    let db_dir = PathBuf::from(&rt.config().db_dir_path);
    let cache_dir = PathBuf::from(&rt.config().media_cache_dir_path);
    let staging_buf = validate_optional_staging_dir(staging_dir_path.as_deref(), &db_dir)?;
    if let Some(ref staging_path) = staging_buf {
        remember_staging_dir(staging_path);
    }
    let now_ms = Utc::now().timestamp_millis();

    let breakdown = inspect_local_storage_breakdown(
        rt.storage(),
        StorageInspectParams {
            db_dir: &db_dir,
            cache_dir: &cache_dir,
            staging_dir: staging_buf.as_deref(),
            available_bytes,
            probe_source,
            media_cache_quota_bytes: policy.media_cache_quota_bytes,
            cleanup_mode: &policy.cleanup_mode,
            now_ms,
        },
    )
    .await?;

    Ok(map_breakdown_dto(breakdown))
}

/// Executes consent-gated local storage cleanup across the 4 independent categories while
/// preserving 100% of `messages` and `fts_messages` (`STO-01/02/03`).
pub async fn execute_storage_cleanup(
    plan: StorageCleanupPlanDto,
) -> Result<StorageCleanupResultDto, CoreError> {
    if plan.clean_local_only_media_over_14d && !plan.explicit_permanent_loss_ack {
        return Err(CoreError::invalid_input(
            "error.storage.permanent_loss_ack_required",
        ));
    }
    let rt = get_runtime()?;
    let db_dir = PathBuf::from(&rt.config().db_dir_path);
    let cache_dir = PathBuf::from(&rt.config().media_cache_dir_path);
    let staging_buf = validate_optional_staging_dir(plan.staging_dir_path.as_deref(), &db_dir)?;
    if let Some(ref staging_path) = staging_buf {
        remember_staging_dir(staging_path);
    }
    let core_plan = build_core_cleanup_plan(&plan);
    let now_ms = Utc::now().timestamp_millis();

    let file_outcome = execute_local_storage_cleanup(
        rt.storage(),
        &cache_dir,
        staging_buf.as_deref(),
        &core_plan,
        now_ms,
    )
    .await?;

    let sqlite_reclaimed_bytes = if plan.optimize_sqlite_in_place {
        run_async_sqlite_maintenance(&rt).await?.reclaimed_bytes
    } else {
        0
    };
    let total_freed_bytes = file_outcome
        .freed_orphans_bytes
        .saturating_add(file_outcome.freed_recoverable_media_bytes)
        .saturating_add(file_outcome.freed_local_only_media_bytes)
        .saturating_add(sqlite_reclaimed_bytes);
    record_cleanup_freed(&rt, total_freed_bytes);

    Ok(StorageCleanupResultDto {
        freed_orphans_bytes: file_outcome.freed_orphans_bytes,
        freed_recoverable_media_bytes: file_outcome.freed_recoverable_media_bytes,
        freed_local_only_media_bytes: file_outcome.freed_local_only_media_bytes,
        sqlite_reclaimed_bytes,
        total_freed_bytes,
        evicted_entries: file_outcome.evicted_entries,
        text_messages_preserved: true,
    })
}

/// Reads the persisted client storage policy from `local_meta` (defaults to `ASK_BEFORE_FREE`
/// and `500 MiB` quota).
pub async fn get_storage_policy() -> Result<StoragePolicyDto, CoreError> {
    let rt = get_runtime()?;
    load_storage_policy(&rt).await
}

/// Updates the persisted client storage policy in `local_meta`.
pub async fn set_storage_policy(policy: StoragePolicyDto) -> Result<StoragePolicyDto, CoreError> {
    let mode = match policy.cleanup_mode.trim() {
        CLEANUP_MODE_ASK_BEFORE_FREE => CLEANUP_MODE_ASK_BEFORE_FREE,
        CLEANUP_MODE_AUTO_RECOVERABLE_14D => CLEANUP_MODE_AUTO_RECOVERABLE_14D,
        _ => return Err(CoreError::invalid_input("error.common.invalid_input")),
    };
    let rt = get_runtime()?;
    rt.storage()
        .writer()
        .set_local_meta(META_STORAGE_CLEANUP_MODE, mode)
        .await?;
    rt.storage()
        .writer()
        .set_local_meta(
            META_MEDIA_CACHE_QUOTA_BYTES,
            policy.media_cache_quota_bytes.to_string(),
        )
        .await?;
    Ok(StoragePolicyDto {
        cleanup_mode: mode.to_owned(),
        media_cache_quota_bytes: policy.media_cache_quota_bytes,
    })
}

/// Records host-native available disk bytes (`"HOST_NATIVE"`), honoring `storage_cleanup_mode`
/// (`0` silent deletions under default `ASK_BEFORE_FREE`).
pub async fn report_host_available_disk_bytes(
    available_bytes: u64,
) -> Result<StoragePressureReportDto, CoreError> {
    let rt = get_runtime()?;
    seed_host_disk_probe(&rt, available_bytes);
    evaluate_storage_pressure_with_policy(&rt, available_bytes).await
}

pub(super) async fn load_storage_policy(rt: &CoreRuntime) -> Result<StoragePolicyDto, CoreError> {
    let mode = rt
        .read_non_empty_meta(META_STORAGE_CLEANUP_MODE)
        .await?
        .filter(|m| m == CLEANUP_MODE_ASK_BEFORE_FREE || m == CLEANUP_MODE_AUTO_RECOVERABLE_14D)
        .unwrap_or_else(|| CLEANUP_MODE_ASK_BEFORE_FREE.to_owned());
    let quota = rt
        .read_non_empty_meta(META_MEDIA_CACHE_QUOTA_BYTES)
        .await?
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(DEFAULT_MEDIA_CACHE_QUOTA_BYTES);
    Ok(StoragePolicyDto {
        cleanup_mode: mode,
        media_cache_quota_bytes: quota,
    })
}

pub(super) async fn evaluate_storage_pressure_with_policy(
    rt: &CoreRuntime,
    available_bytes: u64,
) -> Result<StoragePressureReportDto, CoreError> {
    let policy = load_storage_policy(rt).await?;
    let auto_clean = policy.cleanup_mode == CLEANUP_MODE_AUTO_RECOVERABLE_14D;

    let (after_bytes, freed_bytes, low_active) =
        if auto_clean && available_bytes < LOW_DISK_THRESHOLD_BYTES {
            let cache_dir = Path::new(&rt.config().media_cache_dir_path);
            let now_ms = Utc::now().timestamp_millis();
            let warning = evict_lru_media_if_low_disk(
                rt.storage(),
                cache_dir,
                available_bytes,
                LowDiskPolicy::default(),
                now_ms,
            )
            .await?;
            match warning {
                Some(w) => (w.available_bytes_after, w.freed_bytes, w.still_low),
                None => (available_bytes, 0, true),
            }
        } else {
            (
                available_bytes,
                0,
                available_bytes < LOW_DISK_THRESHOLD_BYTES,
            )
        };

    rt.phase4()
        .set_storage_pressure_stats(after_bytes, freed_bytes);
    seed_host_disk_probe(rt, after_bytes);
    if freed_bytes > 0 {
        record_low_storage_eviction_telemetry(rt);
    }

    let remaining_cache_bytes = sum_ready_media_bytes(rt).await.unwrap_or(0);
    Ok(StoragePressureReportDto {
        available_bytes: after_bytes,
        threshold_bytes: LOW_DISK_THRESHOLD_BYTES,
        low_storage_active: low_active,
        freed_bytes,
        remaining_cache_bytes,
        text_messages_preserved: true,
    })
}

/// Async yielding `incremental_vacuum(512)` loop (up to 20 steps), aborting immediately if a
/// voice/video call is active and returning real on-disk `(db + wal)` reclaimed bytes (`MED-W51-04`).
pub(super) async fn run_async_sqlite_maintenance(
    rt: &CoreRuntime,
) -> Result<MaintenanceReportDto, CoreError> {
    let db_path = PathBuf::from(&rt.config().db_dir_path).join("chat_core.db");
    let size_before = measure_db_and_wal_bytes(&db_path);
    let mut wal_checkpointed = false;
    let mut busy_count = 0_u32;
    let mut ran_vacuum = false;

    for step in 0..INCREMENTAL_VACUUM_MAX_STEPS {
        if rt.call_state().has_active_call() {
            break;
        }
        let stats = rt
            .storage()
            .writer()
            .run_incremental_vacuum_step(INCREMENTAL_VACUUM_STEP_PAGES, step == 0)
            .await?;
        if step == 0 {
            wal_checkpointed = stats.checkpoint.busy == 0;
            busy_count = u32::try_from(stats.checkpoint.busy.max(0)).unwrap_or(0);
        }
        if stats.freelist_count_after < stats.freelist_count_before {
            ran_vacuum = true;
        }
        if stats.freelist_count_after == 0
            || stats.freelist_count_after >= stats.freelist_count_before
        {
            break;
        }
        tokio::task::yield_now().await;
    }

    if ran_vacuum && !rt.call_state().has_active_call() {
        let final_step = rt
            .storage()
            .writer()
            .run_incremental_vacuum_step(0, true)
            .await?;
        wal_checkpointed = wal_checkpointed && final_step.checkpoint.busy == 0;
    }

    let size_after = measure_db_and_wal_bytes(&db_path);
    let reclaimed_bytes = size_before.saturating_sub(size_after);
    record_sqlite_health_telemetry(rt, busy_count, reclaimed_bytes, None);

    Ok(MaintenanceReportDto {
        reclaimed_bytes,
        wal_checkpointed,
    })
}

fn build_core_cleanup_plan(plan: &StorageCleanupPlanDto) -> StorageCleanupPlan {
    let conv_filter = plan
        .conversation_id_filter
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    StorageCleanupPlan {
        clean_orphans_and_temp: plan.clean_orphans_and_temp,
        clean_recoverable_media_under_14d: plan.clean_recoverable_media_under_14d,
        clean_local_only_media_over_14d: plan.clean_local_only_media_over_14d,
        explicit_permanent_loss_ack: plan.explicit_permanent_loss_ack,
        conversation_id_filter: conv_filter,
    }
}

fn record_cleanup_freed(rt: &CoreRuntime, total_freed_bytes: u64) {
    if total_freed_bytes > 0 {
        let updated_avail = rt
            .phase4()
            .available_bytes()
            .saturating_add(total_freed_bytes);
        rt.phase4()
            .set_storage_pressure_stats(updated_avail, total_freed_bytes);
        record_low_storage_eviction_telemetry(rt);
    }
}

fn map_breakdown_dto(breakdown: StorageBreakdown) -> StorageBreakdownDto {
    StorageBreakdownDto {
        available_bytes: breakdown.available_bytes,
        probe_source: breakdown.probe_source,
        alert_level: map_alert_level(breakdown.alert_level),
        sqlite_db_bytes: breakdown.sqlite_db_bytes,
        sqlite_wal_bytes: breakdown.sqlite_wal_bytes,
        sqlite_shm_bytes: breakdown.sqlite_shm_bytes,
        sqlite_keymeta_bytes: breakdown.sqlite_keymeta_bytes,
        sqlite_reclaimable_bytes: breakdown.sqlite_reclaimable_bytes,
        images_bytes: breakdown.images_bytes,
        videos_bytes: breakdown.videos_bytes,
        audio_bytes: breakdown.audio_bytes,
        documents_bytes: breakdown.documents_bytes,
        thumbnails_bytes: breakdown.thumbnails_bytes,
        orphans_and_temp_bytes: breakdown.orphans_and_temp_bytes,
        recoverable_under_14d_bytes: breakdown.recoverable_under_14d_bytes,
        local_only_over_14d_bytes: breakdown.local_only_over_14d_bytes,
        total_app_bytes: breakdown.total_app_bytes,
        media_cache_quota_bytes: breakdown.media_cache_quota_bytes,
        cleanup_mode: breakdown.cleanup_mode,
        per_conversation: breakdown
            .per_conversation
            .into_iter()
            .map(|c| ConversationStorageUsageDto {
                conversation_id: c.conversation_id,
                title: c.title,
                total_bytes: c.total_bytes,
                recoverable_under_14d_bytes: c.recoverable_under_14d_bytes,
                local_only_over_14d_bytes: c.local_only_over_14d_bytes,
                item_count: c.item_count,
            })
            .collect(),
    }
}

async fn sum_ready_media_bytes(rt: &CoreRuntime) -> Result<u64, CoreError> {
    let total = rt
        .storage()
        .reader()
        .execute(|conn| {
            let n: i64 = conn.query_row(
                "SELECT COALESCE(SUM(size_bytes), 0) FROM media_cache WHERE download_status = 'READY'",
                [],
                |r| r.get(0),
            )?;
            Ok(u64::try_from(n.max(0)).unwrap_or(0))
        })
        .await?;
    Ok(total)
}

const fn map_alert_level(level: StorageAlertLevel) -> StorageAlertLevelDto {
    match level {
        StorageAlertLevel::None => StorageAlertLevelDto::None,
        StorageAlertLevel::Info => StorageAlertLevelDto::Info,
        StorageAlertLevel::Warning => StorageAlertLevelDto::Warning,
        StorageAlertLevel::Critical => StorageAlertLevelDto::Critical,
    }
}
