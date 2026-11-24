//! Adaptive Heartbeat (`US-024`) piggybacking, early NAT cut step-down, and zero-timer shutdown tests.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use chat_proto::v1 as proto;

use crate::secrets::SecretString;

use super::super::adaptive_heartbeat::{
    AdaptiveHeartbeatConfig, AdaptiveHeartbeatEngine, AdaptiveHeartbeatTracker, HeartbeatAction,
    WsLifecycleState, compute_step_down_interval,
};
use super::super::io_loop::{WsIoLoopCtx, run_ws_io_loop};
use super::super::{WsClientConfig, WsClientHandle, WsPushEvent, WsTransport as _};
use super::fixtures::{make_text_payload, mock_handshake};

#[tokio::test]
async fn ws_io_loop_sends_keepalive_pings_and_closes_on_heartbeat_timeout() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
    let server_task = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.expect("accept");
        let mut ws = tokio_tungstenite::accept_async(tcp)
            .await
            .expect("accept ws");
        // Receive the first client keepalive Ping and reply Pong, then stop polling `ws`
        // so tungstenite does not auto-reply to subsequent Pings (simulating half-open peer).
        let mut saw_ping = false;
        while let Some(Ok(frame)) = ws.next().await {
            if let WsMessage::Ping(data) = frame {
                saw_ping = true;
                ws.send(WsMessage::Pong(data)).await.expect("send pong");
                break;
            }
        }
        let _ = done_rx.await;
        saw_ping
    });

    let (client_stream, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
        .await
        .expect("connect");
    let (out_tx, out_rx) = tokio::sync::mpsc::channel(8);
    let (push_tx, mut push_rx) = tokio::sync::mpsc::channel(8);
    let hb_cfg = AdaptiveHeartbeatConfig::with_custom_durations(
        Duration::from_millis(50),
        Duration::from_millis(20),
        Duration::from_millis(80),
        Duration::from_secs(20),
    );
    let hb_tracker = Arc::new(AdaptiveHeartbeatTracker::new(
        hb_cfg.foreground_interval,
        hb_cfg.min_step_down_interval,
    ));
    let ctx = WsIoLoopCtx {
        self_outbound_tx: out_tx.clone(),
        push_tx,
        pending: Arc::new(Mutex::new(HashMap::new())),
        supports_zstd: true,
        heartbeat_config: hb_cfg,
        heartbeat_tracker: Arc::clone(&hb_tracker),
        smart_heartbeat_tracker: None,
    };

    // Act
    let loop_task = tokio::spawn(run_ws_io_loop(client_stream, out_rx, ctx));
    let ev = tokio::time::timeout(Duration::from_secs(2), push_rx.recv())
        .await
        .expect("timeout waiting for heartbeat disconnect")
        .expect("disconnect event");
    let _ = done_tx.send(());
    loop_task.await.expect("loop task");
    let saw_ping = server_task.await.expect("server task");
    drop(out_tx);

    // Assert
    assert!(saw_ping, "expected client to emit periodic WsMessage::Ping");
    assert!(matches!(
        ev,
        WsPushEvent::Disconnected { ref reason } if reason == "heartbeat timeout"
    ));
    assert_eq!(hb_tracker.step_down_count(), 1);
    assert!(hb_tracker.current_interval() < Duration::from_millis(50));
}

#[test]
fn adaptive_heartbeat_engine_piggybacks_and_detects_5s_early_nat_cut() {
    // Arrange
    let cfg = AdaptiveHeartbeatConfig::from_server_hello_secs(45);
    let mut engine = AdaptiveHeartbeatEngine::new(cfg.foreground_interval, cfg, 0);

    // Act & Assert: Ping piggybacking resets timer on outbound + inbound data
    engine.on_data_sent(30_000);
    assert_eq!(
        engine.poll(45_000),
        HeartbeatAction::WaitUntil {
            deadline_ms: 75_000
        }
    );
    engine.on_data_received(60_000);
    assert_eq!(
        engine.poll(104_999),
        HeartbeatAction::WaitUntil {
            deadline_ms: 105_000
        }
    );

    // Idle until t=105s -> Ping(1), then 5s pong timeout at t=110s -> step-down 45s -> 30s
    assert_eq!(engine.poll(105_000), HeartbeatAction::SendPing { seq: 1 });
    assert_eq!(
        engine.poll(109_999),
        HeartbeatAction::WaitUntil {
            deadline_ms: 110_000
        }
    );
    assert_eq!(
        engine.poll(110_000),
        HeartbeatAction::EarlyNatCutTimeout {
            next_interval: Duration::from_secs(30)
        }
    );
}

#[test]
fn adaptive_heartbeat_tracker_steps_down_ladder_and_resets_on_network_change() {
    // Arrange
    let tracker = AdaptiveHeartbeatTracker::new(Duration::from_secs(45), Duration::from_secs(15));

    // Act & Assert: 45s -> 30s -> 20s -> 15s (floor 15s), then reset on network switch
    assert_eq!(tracker.record_early_nat_cut(), Duration::from_secs(30));
    assert_eq!(tracker.record_early_nat_cut(), Duration::from_secs(20));
    assert_eq!(tracker.record_early_nat_cut(), Duration::from_secs(15));
    assert_eq!(tracker.record_early_nat_cut(), Duration::from_secs(15));
    assert_eq!(tracker.step_down_count(), 4);
    assert_eq!(tracker.on_network_changed(), Duration::from_secs(45));
    assert_eq!(tracker.step_down_count(), 0);
    assert_eq!(
        compute_step_down_interval(Duration::from_secs(60), Duration::from_secs(15)),
        Duration::from_secs(45)
    );
}

#[test]
fn adaptive_heartbeat_engine_background_shutdown_respects_active_call_guard() {
    // Arrange
    let cfg = AdaptiveHeartbeatConfig::default();
    let mut engine = AdaptiveHeartbeatEngine::new(cfg.foreground_interval, cfg, 0);

    // Act 1: Background WITH active call -> stays alive
    engine.set_lifecycle(WsLifecycleState::Background, true, 1_000);
    assert!(matches!(
        engine.poll(25_000),
        HeartbeatAction::WaitUntil { .. }
    ));

    // Act 2: Call ends in Background -> shuts down cleanly after 20s grace
    engine.set_lifecycle(WsLifecycleState::Background, false, 25_000);
    assert_eq!(
        engine.poll(44_999),
        HeartbeatAction::WaitUntil {
            deadline_ms: 45_000
        }
    );
    assert_eq!(engine.poll(45_000), HeartbeatAction::ShutdownBackground);
}

#[tokio::test]
async fn ws_client_piggybacks_pings_and_shuts_down_zero_timer_in_background() {
    // Arrange
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server_task = tokio::spawn(run_ping_counting_ws_server(listener));
    let mut cfg = WsClientConfig::new(
        format!("ws://{addr}/v1/ws"),
        SecretString::new("jwt-secret-123"),
        "dev-adaptive-1",
        proto::Platform::Android,
        "0.2.0",
    );
    cfg.adaptive_heartbeat = Some(AdaptiveHeartbeatConfig::with_custom_durations(
        Duration::from_millis(120),
        Duration::from_millis(40),
        Duration::from_millis(60),
        Duration::from_millis(80),
    ));

    // Act: active traffic piggybacks pings; Background closes cleanly with 0 timers
    let (client, mut push_rx) = WsClientHandle::connect(cfg).await.expect("connect");
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        client
            .send_fire_and_forget(make_text_payload(8))
            .await
            .expect("send data");
    }
    client
        .set_lifecycle_state(WsLifecycleState::Background, false)
        .await;
    let ev = tokio::time::timeout(Duration::from_secs(2), push_rx.recv())
        .await
        .expect("bg shutdown timeout")
        .expect("bg shutdown event");
    let (ping_count, saw_close) = server_task.await.expect("server task");

    // Assert
    assert_eq!(ping_count, 0, "piggybacking must suppress redundant Pings");
    assert!(saw_close, "client must send clean Close on background idle");
    assert!(
        matches!(ev, WsPushEvent::Disconnected { ref reason } if reason == "background idle shutdown")
    );
    assert!(
        client.is_closed(),
        "I/O loop must exit completely (0 active timers)"
    );
}

async fn run_ping_counting_ws_server(listener: TcpListener) -> (usize, bool) {
    let (tcp, _) = listener.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(tcp)
        .await
        .expect("accept ws");
    mock_handshake(&mut ws).await;
    let mut ping_count = 0_usize;
    let mut saw_close = false;
    while let Some(Ok(frame)) = ws.next().await {
        match frame {
            WsMessage::Ping(d) => {
                ping_count += 1;
                let _ = ws.send(WsMessage::Pong(d)).await;
            }
            WsMessage::Close(_) => {
                saw_close = true;
                break;
            }
            _ => {}
        }
    }
    (ping_count, saw_close)
}
