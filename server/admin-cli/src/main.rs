//! Local administrative CLI (`chat-admin-cli`) communicating over `/run/chat-server/admin.sock`
//! (Unix) or loopback TCP (Windows), plus `SIGHUP` hot config reload and offline AEAD backup
//! commands (`WP-02`, `WP-36`, `US-042`, `SEC-G2-L03`).

mod backup_cmd;

use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use uuid::Uuid;

use chat_common::error::AppError;

use backup_cmd::{BackupCryptoArgs, run_backup_open, run_backup_seal};

#[cfg(unix)]
const DEFAULT_SOCKET_TARGET: &str = "/run/chat-server/admin.sock";
#[cfg(not(unix))]
const DEFAULT_SOCKET_TARGET: &str = "127.0.0.1:9092";

const IO_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 256 * 1024;

#[derive(Debug, Parser)]
#[command(
    name = "chat-admin-cli",
    version,
    about = "Chat Server local admin CLI (stats, cluster-status, kick, revoke, reset-password-token, config-reload, backup-seal, backup-open)"
)]
struct Cli {
    /// Path to the local gateway admin Unix socket (Unix) or loopback host:port (non-Unix).
    #[arg(long, default_value = DEFAULT_SOCKET_TARGET)]
    socket: String,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand, PartialEq, Eq)]
enum Command {
    /// Show live gateway stats (`GET /admin/v1/stats`).
    Stats,
    /// Show multi-node cluster, shard, replica & media region status (`GET /admin/v1/cluster/status`).
    ClusterStatus,
    /// Kick and revoke all active sessions for a user (`POST /admin/v1/users/{user_id}/kick`).
    Kick {
        /// Target user UUID.
        user_id: Uuid,
    },
    /// Revoke a single device session (`POST /admin/v1/devices/{device_id}/revoke`).
    Revoke {
        /// Target device UUID.
        device_id: Uuid,
    },
    /// Issue a one-time 15-minute password reset token (`POST /admin/v1/users/{user_id}/reset-password-token`).
    ResetPasswordToken {
        /// Target user UUID.
        user_id: Uuid,
    },
    /// Reload runtime configuration via admin socket or `SIGHUP` (`POST /admin/v1/config/reload`).
    ConfigReload {
        /// Optional `chat-gateway` PID to signal `SIGHUP` directly on Unix.
        #[arg(long)]
        pid: Option<u32>,
    },
    /// Encrypt a backup file offline with `Argon2id` + `ChaCha20-Poly1305` AEAD (`SEC-G2-L03`).
    BackupSeal(BackupCryptoArgs),
    /// Verify AEAD tags and decrypt a sealed backup file offline (`SEC-G2-L03`).
    BackupOpen(BackupCryptoArgs),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AdminHttpRequest {
    method: &'static str,
    path: String,
}

impl Command {
    fn to_http_request(&self) -> Option<AdminHttpRequest> {
        match self {
            Self::Stats => Some(AdminHttpRequest {
                method: "GET",
                path: "/admin/v1/stats".to_owned(),
            }),
            Self::ClusterStatus => Some(AdminHttpRequest {
                method: "GET",
                path: "/admin/v1/cluster/status".to_owned(),
            }),
            Self::Kick { user_id } => Some(AdminHttpRequest {
                method: "POST",
                path: format!("/admin/v1/users/{user_id}/kick"),
            }),
            Self::Revoke { device_id } => Some(AdminHttpRequest {
                method: "POST",
                path: format!("/admin/v1/devices/{device_id}/revoke"),
            }),
            Self::ResetPasswordToken { user_id } => Some(AdminHttpRequest {
                method: "POST",
                path: format!("/admin/v1/users/{user_id}/reset-password-token"),
            }),
            Self::ConfigReload { pid: Some(_) } | Self::BackupSeal(_) | Self::BackupOpen(_) => None,
            Self::ConfigReload { pid: None } => Some(AdminHttpRequest {
                method: "POST",
                path: "/admin/v1/config/reload".to_owned(),
            }),
        }
    }
}

#[allow(clippy::print_stdout, clippy::print_stderr)]
#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Command::ConfigReload { pid: Some(pid) } => return handle_sighup_reload(pid),
        Command::BackupSeal(args) => return emit_local_result(run_backup_seal(args).await),
        Command::BackupOpen(args) => return emit_local_result(run_backup_open(args).await),
        _ => {}
    }

    let Some(req) = cli.command.to_http_request() else {
        eprintln!("{{\"error\":\"unreachable command state\"}}");
        return ExitCode::FAILURE;
    };

    match execute_socket_request(&cli.socket, &req).await {
        Ok((status, body)) => {
            println!("{body}");
            if (200..300).contains(&status) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(err) => {
            eprintln!("{{\"error\":\"{}\"}}", err.client_message());
            ExitCode::FAILURE
        }
    }
}

#[allow(clippy::print_stdout, clippy::print_stderr)]
fn handle_sighup_reload(pid: u32) -> ExitCode {
    match send_sighup_to_pid(pid) {
        Ok(()) => {
            println!("{{\"sighup_sent\":true,\"pid\":{pid}}}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{{\"error\":\"{}\"}}", err.client_message());
            ExitCode::FAILURE
        }
    }
}

#[allow(clippy::print_stdout, clippy::print_stderr)]
fn emit_local_result(res: Result<String, AppError>) -> ExitCode {
    match res {
        Ok(json_body) => {
            println!("{json_body}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{{\"error\":\"{}\"}}", err.client_message());
            ExitCode::FAILURE
        }
    }
}

async fn send_http_over_stream<S>(
    mut stream: S,
    req: &AdminHttpRequest,
) -> Result<(u16, String), AppError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let raw_req = format!(
        "{} {} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        req.method, req.path
    );

    tokio::time::timeout(IO_TIMEOUT, stream.write_all(raw_req.as_bytes()))
        .await
        .map_err(|_| AppError::ExternalUnavailable {
            service: "admin_socket_write_timeout",
        })?
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    // Half-close write side before reading response; some stream types reject shutdown after peer close.
    let _ = stream.shutdown().await;

    let mut raw_resp = Vec::new();
    let mut limited = stream.take(MAX_RESPONSE_BYTES as u64);
    tokio::time::timeout(IO_TIMEOUT, limited.read_to_end(&mut raw_resp))
        .await
        .map_err(|_| AppError::ExternalUnavailable {
            service: "admin_socket_read_timeout",
        })?
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    parse_http_response(&raw_resp)
}

fn parse_http_response(raw: &[u8]) -> Result<(u16, String), AppError> {
    let text = std::str::from_utf8(raw).map_err(|_| AppError::InvalidInput {
        message: "non-UTF8 response from admin socket".to_owned(),
    })?;
    let (head, body) = text
        .split_once("\r\n\r\n")
        .or_else(|| text.split_once("\n\n"))
        .ok_or_else(|| AppError::InvalidInput {
            message: "incomplete HTTP response from admin socket".to_owned(),
        })?;

    let status_line = head.lines().next().ok_or_else(|| AppError::InvalidInput {
        message: "missing HTTP status line".to_owned(),
    })?;
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| AppError::InvalidInput {
            message: "invalid HTTP status code".to_owned(),
        })?;

    Ok((status_code, body.to_owned()))
}

#[cfg(unix)]
async fn execute_socket_request(
    socket_path: &str,
    req: &AdminHttpRequest,
) -> Result<(u16, String), AppError> {
    let stream = tokio::net::UnixStream::connect(socket_path)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    send_http_over_stream(stream, req).await
}

#[cfg(not(unix))]
async fn execute_socket_request(
    socket_addr: &str,
    req: &AdminHttpRequest,
) -> Result<(u16, String), AppError> {
    let addr: std::net::SocketAddr = socket_addr.parse().map_err(|_| AppError::InvalidInput {
        message: "non-Unix admin socket target must be a loopback host:port".to_owned(),
    })?;
    if !addr.ip().is_loopback() {
        return Err(AppError::Forbidden);
    }
    let stream = tokio::net::TcpStream::connect(addr)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    send_http_over_stream(stream, req).await
}

#[cfg(unix)]
fn send_sighup_to_pid(pid: u32) -> Result<(), AppError> {
    let status = std::process::Command::new("kill")
        .args(["-HUP", &pid.to_string()])
        .status()
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    if !status.success() {
        return Err(AppError::InvalidInput {
            message: format!("failed to send SIGHUP to pid {pid}"),
        });
    }
    Ok(())
}

#[cfg(not(unix))]
fn send_sighup_to_pid(_pid: u32) -> Result<(), AppError> {
    Err(AppError::InvalidInput {
        message:
            "SIGHUP by PID is only supported on Unix; omit --pid to reload via loopback socket"
                .to_owned(),
    })
}

#[cfg(test)]
mod tests;
