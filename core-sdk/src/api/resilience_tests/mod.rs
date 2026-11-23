//! End-to-end unit tests for `BLK-G3-02` & `HRK-G3-02`: offline session restore (`<= 50 ms`),
//! logout/`ForceLogout` metadata cleanup, cold-start auto-refresh + WS reconnect supervisor
//! (`ExponentialBackoff` + `ServerDraining`), live `GapDetected` delta pull, live
//! `ConversationEvent`/`UserBlockSyncEvent`, and Mobile `Background` WS disconnect (`US-024`).

/// flutter_rust_bridge:ignore
mod live_gap_and_lifecycle;
/// flutter_rust_bridge:ignore
mod session_and_drain;
