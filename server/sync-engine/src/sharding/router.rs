//! Consistent 16-bit hash-ring `ShardRouter` keyed by `conversation_id` (`US-044`, `database-design.md`).

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use chat_common::error::AppError;

use super::{DEFAULT_SHARD_ID, SHARD_HASH_RING_MAX};

const SHARD_HASH_DOMAIN: &[u8] = b"chat-shard-ring-v1:";

/// Operational lifecycle state matching `cluster_shard_map.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ShardStatus {
    Active,
    Migrating,
    ReadOnly,
}

/// Contiguous inclusive slot range `[hash_range_start..=hash_range_end]` owned by one shard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShardRange {
    pub shard_id: i16,
    pub hash_range_start: u16,
    pub hash_range_end: u16,
    pub primary_dsn_key: String,
    pub replica_dsn_keys: Vec<String>,
    pub status: ShardStatus,
}

/// Deterministic, platform-independent consistent hash slot (`0..=65535`) for `conversation_id`.
#[must_use]
pub fn conversation_hash_slot(conversation_id: Uuid) -> u16 {
    let mut hasher = Sha256::new();
    hasher.update(SHARD_HASH_DOMAIN);
    hasher.update(conversation_id.as_bytes());
    let digest = hasher.finalize();
    let b0 = digest.first().copied().unwrap_or(0);
    let b1 = digest.get(1).copied().unwrap_or(0);
    u16::from_be_bytes([b0, b1])
}

/// Consistent hash-ring router partitioning `conversation_id` across `PostgreSQL` shards (`US-044`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardRouter {
    ranges: Vec<ShardRange>,
}

impl Default for ShardRouter {
    fn default() -> Self {
        Self::single_node_default()
    }
}

impl ShardRouter {
    /// Single-node shard `0` covering `0..=65535` (100% compatible with GĐ1–GĐ3 deployments).
    #[must_use]
    pub fn single_node_default() -> Self {
        Self {
            ranges: vec![ShardRange {
                shard_id: DEFAULT_SHARD_ID,
                hash_range_start: 0,
                hash_range_end: SHARD_HASH_RING_MAX,
                primary_dsn_key: "primary".to_owned(),
                replica_dsn_keys: Vec::new(),
                status: ShardStatus::Active,
            }],
        }
    }

    /// Constructs a validated shard router covering the complete `0..=65535` ring without gaps or overlaps.
    pub fn from_ranges(mut ranges: Vec<ShardRange>) -> Result<Self, AppError> {
        if ranges.is_empty() {
            return Err(AppError::InvalidInput {
                message: "cluster_shard_map must contain at least one shard range".to_owned(),
            });
        }
        ranges.sort_by_key(|r| r.hash_range_start);

        let mut expected_start = 0_u32;
        for range in &ranges {
            validate_single_range(range, expected_start)?;
            expected_start = u32::from(range.hash_range_end) + 1;
        }
        if expected_start != u32::from(SHARD_HASH_RING_MAX) + 1 {
            return Err(AppError::InvalidInput {
                message: "shard ranges must cover full 0..=65535 hash ring".to_owned(),
            });
        }
        Ok(Self { ranges })
    }

    /// Splits `0..=65535` evenly across `shard_count` (`1..=256`) active shards.
    pub fn uniform(shard_count: i16) -> Result<Self, AppError> {
        if !(1..=256).contains(&shard_count) {
            return Err(AppError::InvalidInput {
                message: format!("shard_count must be within 1..=256, got {shard_count}"),
            });
        }
        let count_u32 = u32::try_from(shard_count).unwrap_or(1);
        let total_slots = u32::from(SHARD_HASH_RING_MAX) + 1;
        let base_width = total_slots / count_u32;
        let remainder = total_slots % count_u32;

        let mut ranges = Vec::with_capacity(usize::try_from(count_u32).unwrap_or(1));
        let mut cursor = 0_u32;
        for idx in 0..count_u32 {
            let width = base_width + u32::from(idx < remainder);
            let end = cursor + width - 1;
            let shard_id = i16::try_from(idx).unwrap_or(0);
            ranges.push(ShardRange {
                shard_id,
                hash_range_start: u16::try_from(cursor).unwrap_or(0),
                hash_range_end: u16::try_from(end).unwrap_or(SHARD_HASH_RING_MAX),
                primary_dsn_key: format!("shard_{shard_id}_primary"),
                replica_dsn_keys: Vec::new(),
                status: ShardStatus::Active,
            });
            cursor = end + 1;
        }
        Self::from_ranges(ranges)
    }

    /// Routes `conversation_id` to its authoritative [`ShardRange`] in `O(log N)`.
    #[must_use]
    pub fn route(&self, conversation_id: Uuid) -> &ShardRange {
        let slot = conversation_hash_slot(conversation_id);
        let idx = self
            .ranges
            .partition_point(|r| r.hash_range_end < slot)
            .min(self.ranges.len().saturating_sub(1));
        self.ranges
            .get(idx)
            .or_else(|| self.ranges.first())
            .unwrap_or_else(|| unreachable_fallback(&self.ranges))
    }

    /// Returns the deterministic `shard_id` for `conversation_id`.
    #[must_use]
    pub fn shard_id_for(&self, conversation_id: Uuid) -> i16 {
        self.route(conversation_id).shard_id
    }

    /// Returns all configured shard ranges in ascending ring order.
    #[must_use]
    pub fn ranges(&self) -> &[ShardRange] {
        &self.ranges
    }
}

fn validate_single_range(range: &ShardRange, expected_start: u32) -> Result<(), AppError> {
    if range.shard_id < 0 {
        return Err(AppError::InvalidInput {
            message: format!("shard_id must be >= 0, got {}", range.shard_id),
        });
    }
    if range.primary_dsn_key.trim().is_empty() {
        return Err(AppError::InvalidInput {
            message: format!("shard {} primary_dsn_key must not be empty", range.shard_id),
        });
    }
    if range.hash_range_start > range.hash_range_end {
        return Err(AppError::InvalidInput {
            message: format!("shard {} hash_range_start > hash_range_end", range.shard_id),
        });
    }
    if u32::from(range.hash_range_start) != expected_start {
        return Err(AppError::InvalidInput {
            message: format!(
                "shard {} range gap or overlap: expected start {expected_start}, got {}",
                range.shard_id, range.hash_range_start
            ),
        });
    }
    Ok(())
}

fn unreachable_fallback(ranges: &[ShardRange]) -> &ShardRange {
    // Guaranteed non-empty by `from_ranges` / `single_node_default`.
    static FALLBACK: std::sync::LazyLock<ShardRange> = std::sync::LazyLock::new(|| ShardRange {
        shard_id: DEFAULT_SHARD_ID,
        hash_range_start: 0,
        hash_range_end: SHARD_HASH_RING_MAX,
        primary_dsn_key: "primary".to_owned(),
        replica_dsn_keys: Vec::new(),
        status: ShardStatus::Active,
    });
    ranges.first().unwrap_or(&FALLBACK)
}
