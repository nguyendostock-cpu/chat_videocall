//! Local administrative server (`/run/chat-server/admin.sock` `chmod 0660` on Unix;
//! loopback TCP on non-Unix) for `chat-admin-cli` (`WP-02`, `US-042`, `api-design.md` §3.2 G).

mod cluster_status;
mod domain;
mod handlers;
mod repo;
mod transport;
mod types;

pub use cluster_status::AdminClusterRuntime;
pub use handlers::{AdminSocketState, dispatch_admin_command};
pub use repo::{AdminRepository, PgAdminRepository};
pub use transport::{handle_admin_stream, serve_admin_socket, spawn_sighup_reloader};
pub use types::{
    AdminClusterStatusResponse, AdminConfigReloadResponse, AdminKickResponse,
    AdminResetPasswordTokenResponse, AdminRevokeDeviceResponse, AdminRevokedDevice,
    AdminStatsResponse, CONFIG_ENV_FILE_VAR, ConfigReloadProvider, DEFAULT_ADMIN_UNIX_SOCKET,
    DEFAULT_ADMIN_WINDOWS_ADDR, DEFAULT_CONFIG_ENV_FILE, EnvConfigReloadProvider,
};

#[cfg(test)]
mod tests;
