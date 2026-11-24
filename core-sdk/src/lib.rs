//! Shared Client `core-sdk` Rust library (5 OS: Windows, macOS, Linux, Android, iOS).

#[rustfmt::skip]
#[allow(
    unsafe_code,
    missing_debug_implementations,
    unreachable_pub,
    clippy::all,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::unimplemented,
    clippy::dbg_macro,
    clippy::indexing_slicing,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::await_holding_lock,
    clippy::large_futures,
    clippy::cognitive_complexity,
    clippy::too_many_lines
)]
mod frb_generated;

pub mod api;
/// flutter_rust_bridge:ignore
pub mod backup_transfer;
/// flutter_rust_bridge:ignore
pub mod call_fsm;
/// flutter_rust_bridge:ignore
pub mod e2ee;
/// flutter_rust_bridge:ignore
pub mod media;
/// flutter_rust_bridge:ignore
pub mod secrets;
/// flutter_rust_bridge:ignore
pub mod sfu;
/// flutter_rust_bridge:ignore
pub mod storage;
/// flutter_rust_bridge:ignore
pub mod sync;
/// flutter_rust_bridge:ignore
pub mod telemetry;
/// flutter_rust_bridge:ignore
pub mod transport;
