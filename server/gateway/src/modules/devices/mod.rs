//! Device listing, push-token update & device revocation module (`WP-02`, `US-002`, `US-021`, `US-022`).

mod domain;
mod handlers;
mod repo;
mod types;

pub use handlers::{DevicesState, list_devices, revoke_device, router, update_push_token};
pub use repo::{DevicesRepository, PgDevicesRepository};
pub use types::{DeviceDto, DeviceRow, ListDevicesResponse, UpdatePushTokenRequest};

#[cfg(test)]
mod tests;
