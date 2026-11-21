//! Local administrative CLI (`chat-admin-cli`) communicating over `/run/chat-server/admin.sock`.

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "chat-admin-cli",
    version,
    about = "Chat Server local admin CLI"
)]
struct Cli {
    /// Path to the local gateway admin Unix socket.
    #[arg(long, default_value = "/run/chat-server/admin.sock")]
    socket: String,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Show live gateway stats.
    Stats,
    /// Reload runtime configuration (`SIGHUP` equivalent).
    ReloadConfig,
}

#[allow(clippy::print_stdout)]
fn main() {
    let cli = Cli::parse();
    println!(
        "chat-admin-cli stub ready (socket={}, command={:?})",
        cli.socket, cli.command
    );
}
