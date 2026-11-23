//! Stream transport, socket listeners (`UnixListener` / loopback TCP) & `SIGHUP` reloader.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader};
use tokio::sync::watch;
use tracing::{info, warn};

use chat_common::error::AppError;

use super::domain::{format_http_header, json_error, parse_request_line};
use super::handlers::{AdminSocketState, dispatch_admin_command};
use super::types::MAX_ADMIN_FRAME_BYTES;

/// Handles a single local admin stream (`UnixStream` on Unix, loopback `TcpStream` on Windows,
/// or `tokio::io::DuplexStream` in tests) speaking minimal HTTP/1.1 JSON.
pub async fn handle_admin_stream<S>(stream: S, state: Arc<AdminSocketState>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (reader_half, mut writer_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(reader_half);

    let mut request_line = String::new();
    let read_res =
        tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut request_line)).await;
    if !matches!(read_res, Ok(Ok(n)) if n > 0 && n <= MAX_ADMIN_FRAME_BYTES) {
        return;
    }

    if !drain_http_headers(&mut reader).await {
        let (code, text, body) =
            json_error(400, "Bad Request", "INVALID_INPUT", "Header limit exceeded");
        write_http_response_best_effort(&mut writer_half, code, text, &body).await;
        return;
    }

    let Some((method, path)) = parse_request_line(&request_line) else {
        let (code, text, body) = json_error(
            400,
            "Bad Request",
            "INVALID_INPUT",
            "Malformed request line",
        );
        write_http_response_best_effort(&mut writer_half, code, text, &body).await;
        return;
    };

    let (code, text, body) = dispatch_admin_command(method, path, &state).await;
    write_http_response_best_effort(&mut writer_half, code, text, &body).await;
}

async fn write_http_response_best_effort<W: AsyncWrite + Unpin>(
    writer: &mut W,
    status_code: u16,
    status_text: &str,
    body: &str,
) {
    if let Err(err) = write_http_response(writer, status_code, status_text, body).await {
        tracing::debug!(
            service = "gateway",
            status_code,
            error = %err,
            "admin socket response write failed"
        );
    }
}

/// Starts the Unix Domain Socket listener (`/run/chat-server/admin.sock`, `chmod 0660`) on Unix.
#[cfg(unix)]
pub async fn serve_admin_socket(
    socket_path: &str,
    state: Arc<AdminSocketState>,
    drain_rx: watch::Receiver<bool>,
) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;

    let path = Path::new(socket_path);
    prepare_unix_socket_path(path).await?;
    let listener =
        tokio::net::UnixListener::bind(path).map_err(|err| AppError::Storage(Box::new(err)))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))
        .map_err(|err| AppError::Storage(Box::new(err)))?;

    info!(
        service = "gateway",
        socket_path, "listening on local admin Unix socket (mode 0660)"
    );
    accept_unix_loop(listener, state, drain_rx).await;
    let _ = tokio::fs::remove_file(path).await;
    Ok(())
}

/// Starts a loopback-only TCP admin listener on non-Unix platforms (e.g. Windows dev/test).
#[cfg(not(unix))]
pub async fn serve_admin_socket(
    bind_addr: &str,
    state: Arc<AdminSocketState>,
    drain_rx: watch::Receiver<bool>,
) -> Result<(), AppError> {
    let addr: std::net::SocketAddr = bind_addr.parse().map_err(|_| AppError::InvalidInput {
        message: "non-Unix admin socket address must be a valid loopback SocketAddr".to_owned(),
    })?;
    if !addr.ip().is_loopback() {
        return Err(AppError::Forbidden);
    }

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|err| AppError::Storage(Box::new(err)))?;
    info!(
        service = "gateway",
        bind_addr = %addr,
        "listening on local loopback admin socket"
    );
    accept_tcp_loop(listener, state, drain_rx).await;
    Ok(())
}

/// Spawns a `SIGHUP` handler on Unix that reloads `RuntimeConfigStore` atomically (`US-042`, `ADR-008`).
#[cfg(unix)]
#[must_use]
pub fn spawn_sighup_reloader(
    state: Arc<AdminSocketState>,
    mut drain_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())
        else {
            warn!(service = "gateway", "failed to register SIGHUP handler");
            return;
        };

        loop {
            tokio::select! {
                biased;
                changed = drain_rx.changed() => {
                    if changed.is_err() || *drain_rx.borrow() {
                        break;
                    }
                }
                _ = sig.recv() => {
                    let (status, _, _) =
                        dispatch_admin_command("POST", "/admin/v1/config/reload", &state).await;
                    info!(service = "gateway", status, "processed SIGHUP runtime config reload");
                }
            }
        }
    })
}

/// No-op `SIGHUP` placeholder on non-Unix platforms (use `admin-cli config-reload` over loopback).
#[cfg(not(unix))]
#[must_use]
pub fn spawn_sighup_reloader(
    _state: Arc<AdminSocketState>,
    mut drain_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let _ = drain_rx.changed().await;
    })
}

#[cfg(unix)]
async fn prepare_unix_socket_path(path: &std::path::Path) -> Result<(), AppError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|err| AppError::Storage(Box::new(err)))?;
    }
    if path.exists() {
        let _ = tokio::fs::remove_file(path).await;
    }
    Ok(())
}

#[cfg(unix)]
async fn accept_unix_loop(
    listener: tokio::net::UnixListener,
    state: Arc<AdminSocketState>,
    mut drain_rx: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            biased;
            changed = drain_rx.changed() => {
                if changed.is_err() || *drain_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => spawn_accepted_stream(accepted.map(|(s, _)| s), &state),
        }
    }
}

#[cfg(not(unix))]
async fn accept_tcp_loop(
    listener: tokio::net::TcpListener,
    state: Arc<AdminSocketState>,
    mut drain_rx: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            biased;
            changed = drain_rx.changed() => {
                if changed.is_err() || *drain_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => spawn_accepted_stream(accepted.map(|(s, _)| s), &state),
        }
    }
}

fn spawn_accepted_stream<S>(accepted: std::io::Result<S>, state: &Arc<AdminSocketState>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    match accepted {
        Ok(stream) => {
            let st = Arc::clone(state);
            tokio::spawn(async move {
                handle_admin_stream(stream, st).await;
            });
        }
        Err(err) => {
            warn!(service = "gateway", error = %err, "admin socket accept error");
        }
    }
}

async fn drain_http_headers<R: AsyncRead + Unpin>(reader: &mut BufReader<R>) -> bool {
    let mut header_count = 0_usize;
    loop {
        let mut hdr = String::new();
        let res = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut hdr)).await;
        let Ok(Ok(n)) = res else {
            return true;
        };
        if n == 0 || hdr == "\r\n" || hdr == "\n" {
            return true;
        }
        header_count = header_count.saturating_add(1);
        if header_count > 64 || hdr.len() > 8 * 1024 {
            return false;
        }
    }
}

async fn write_http_response<W: AsyncWrite + Unpin>(
    writer: &mut W,
    status: u16,
    reason: &str,
    body: &str,
) -> std::io::Result<()> {
    let header = format_http_header(status, reason, body.len());
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(body.as_bytes()).await?;
    writer.flush().await
}
