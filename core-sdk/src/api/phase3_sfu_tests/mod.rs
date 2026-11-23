//! Live mock HTTP/WS tests for Phase 3 SFU FRB APIs (`WP-28b`: group calls, Make-Before-Break,
//! `250 ms` viewport debounce & background video pause, `ReconnectMedia`, and `PEER_KICKED`).

/// flutter_rust_bridge:ignore
mod group_and_upgrade;
/// flutter_rust_bridge:ignore
mod viewport_and_reconnect;
/// flutter_rust_bridge:ignore
mod viewport_mock_ws;

use std::sync::Arc;

use tempfile::TempDir;
use tokio::sync::broadcast::Receiver;

use crate::secrets::SecretString;

use super::dto::{ClientPlatform, ConnectionStateDto, CoreEvent};
use super::runtime::{CoreRuntime, get_runtime};
use super::system::{init_core_sdk, set_mobile_secret_tokens};
use super::tests::mock_wire::{make_live_cfg, wait_for_conn_state};

async fn init_authed_and_connect_ws(
    dir: &TempDir,
    http_url: &str,
    ws_url: &str,
    user_id: &str,
    rx: &mut Receiver<CoreEvent>,
) -> Arc<CoreRuntime> {
    init_core_sdk(make_live_cfg(
        dir,
        ClientPlatform::Android,
        http_url,
        ws_url,
        "0.3.0",
        "wp28b-test",
    ))
    .await
    .expect("init");
    let rt = get_runtime().expect("rt");
    rt.persist_session_identity(user_id, "dev-sfu-1")
        .await
        .expect("persist");
    set_mobile_secret_tokens(Some("rt-sfu-1".to_owned())).expect("hydrate");
    rt.http().set_session_credentials(
        Some(SecretString::new("jwt-sfu-1")),
        Some("dev-sfu-1".to_owned()),
    );
    rt.spawn_connect_ws_if_ready();
    wait_for_conn_state(rx, ConnectionStateDto::Connected).await;
    rt
}
