//! Pure Functional Core for device listing projections (`US-002`).

use uuid::Uuid;

use super::types::{DeviceDto, DeviceRow};

/// Maps active [`DeviceRow`] records into public [`DeviceDto`] entries, flagging the caller's device.
#[must_use]
pub(crate) fn map_device_dtos(rows: Vec<DeviceRow>, current_device_id: Uuid) -> Vec<DeviceDto> {
    rows.into_iter()
        .map(|row| DeviceDto {
            is_current: row.id == current_device_id,
            device_id: row.id,
            device_name: row.device_name,
            platform: row.platform,
            app_version: row.app_version,
            last_seen_at: row.last_seen_at,
        })
        .collect()
}
