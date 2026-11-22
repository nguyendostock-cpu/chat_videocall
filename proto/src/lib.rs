//! Shared Protobuf v3 wire contract for Server and Client `core-sdk`.

/// Protocol v1 generated types (`package chat.v1`).
#[allow(clippy::all, clippy::pedantic, unreachable_pub)]
pub mod v1 {
    include!(concat!(env!("OUT_DIR"), "/chat.v1.rs"));
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
