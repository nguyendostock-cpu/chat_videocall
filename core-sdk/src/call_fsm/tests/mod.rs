//! Unit tests for `call_fsm`: 1-1 P2P transitions, Glare tie-breaker, Opus DTX/FEC/RED,
//! BWE Audio-First fallback, ICE cache refresh, Wi-Fi <-> Cellular ICE restart, `20s`
//! `NETWORK_LOST`, `10s` `CallKit` cleanup, `45s` stale push drop, and Zero-PII `Debug`.

mod fixtures;
mod media_and_ice;
mod transitions_and_glare;
