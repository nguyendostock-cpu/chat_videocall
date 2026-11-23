use std::sync::Arc;
use std::time::Duration;

use chrono::{TimeZone, Utc};
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_common::config::{RuntimeConfig, RuntimeConfigStore};
use chat_common::error::ErrorCode;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;
use chat_sync_engine::broker::{
    BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _, SessionRevokedSignal,
};

use super::{
    ForceCloseReason, MAX_DRAIN_JITTER_MS, MIN_DRAIN_JITTER_MS, RegisteredSessionInfo, WsHub,
};
use crate::ws::codec;
use crate::ws::send_queue::{FramePriority, GlobalWsSendBufferBytes};

fn test_clock() -> Arc<FixedClock> {
    let start = Utc.with_ymd_and_hms(2026, 11, 22, 12, 0, 0).unwrap();
    Arc::new(FixedClock::new(start))
}

fn make_session_info(
    user_id: Uuid,
    device_id: Uuid,
    session_ver: u32,
    supports_zstd: bool,
) -> RegisteredSessionInfo {
    RegisteredSessionInfo {
        conn_id: Uuid::now_v7(),
        user_id,
        device_id,
        session_ver,
        supports_zstd,
    }
}

#[tokio::test]
async fn force_logout_delivers_frame_and_triggers_hard_close_deadline() {
    // Arrange
    let hub = WsHub::new(None, test_clock());
    let user_id = Uuid::now_v7();
    let dev_target = Uuid::now_v7();
    let dev_other = Uuid::now_v7();

    let mut reg_target = hub.register_connection(make_session_info(user_id, dev_target, 2, true));
    let mut reg_other = hub.register_connection(make_session_info(user_id, dev_other, 1, true));

    // Act
    let count = hub.force_logout_with_deadline(
        user_id,
        Some(dev_target),
        ErrorCode::SessionRevoked,
        2,
        "DEVICE_REVOKED",
        Duration::from_millis(50),
    );
    let frame = reg_target
        .receiver
        .recv()
        .await
        .expect("target must receive ForceLogout frame");
    let decoded = codec::decode_envelope(&frame.bytes).expect("decode ForceLogout");

    reg_target
        .force_close_rx
        .changed()
        .await
        .expect("hard close signal fires");

    // Assert
    assert_eq!(count, 1);
    assert!(frame.close_after_send);
    assert!(matches!(
        decoded.payload.body,
        Some(wire_payload::Body::ForceLogout(ref fl))
            if fl.code == proto::ErrorCode::SessionRevoked as i32
                && fl.revoked_session_ver == 2
    ));
    assert_eq!(
        *reg_target.force_close_rx.borrow(),
        Some(ForceCloseReason::ForceLogout {
            code: ErrorCode::SessionRevoked
        })
    );
    assert!(reg_other.receiver.try_recv().is_none());
}

#[tokio::test]
async fn graceful_shutdown_broadcasts_draining_waits_for_in_flight_and_releases_bytes() {
    // Arrange
    let store = Arc::new(RuntimeConfigStore::new(RuntimeConfig::default()).unwrap());
    let hub = Arc::new(WsHub::new(Some(Arc::clone(&store)), test_clock()));
    let user_id = Uuid::now_v7();
    let mut reg = hub.register_connection(make_session_info(user_id, Uuid::now_v7(), 1, false));
    let in_flight = hub.track_in_flight();

    let hub_clone = Arc::clone(&hub);
    let conn_id = reg.conn_id;
    let client_task = tokio::spawn(async move {
        let drain_frame = reg
            .receiver
            .recv()
            .await
            .expect("client must receive ServerDraining");
        let decoded = codec::decode_envelope(&drain_frame.bytes).expect("decode draining");
        tokio::time::sleep(Duration::from_millis(20)).await;
        drop(in_flight);
        hub_clone.unregister_connection(conn_id);
        decoded
    });

    // Act
    let summary = hub
        .graceful_shutdown("SIGTERM_DEPLOY", Duration::from_secs(2))
        .await;
    let decoded = client_task.await.expect("client task finishes");

    // Assert
    assert!(store.load().is_draining);
    assert!(summary.in_flight_drained);
    assert!(summary.connections_drained_cleanly);
    assert_eq!(summary.force_closed_connections, 0);
    assert_eq!(summary.remaining_global_buffer_bytes, 0);
    assert_eq!(summary.drain_report.notified_connections, 1);
    assert!(matches!(
        decoded.payload.body,
        Some(wire_payload::Body::ServerDraining(ref sd))
            if sd.reconnect_jitter_min_ms == MIN_DRAIN_JITTER_MS
                && sd.reconnect_jitter_max_ms == MAX_DRAIN_JITTER_MS
    ));
}

#[tokio::test]
async fn broker_session_revocation_listener_pushes_force_logout_automatically() {
    // Arrange
    let hub = Arc::new(WsHub::new(None, test_clock()));
    let broker = Arc::new(InProcessBroker::default());
    let listener = hub.spawn_session_revocation_listener(
        Arc::clone(&broker) as Arc<dyn chat_sync_engine::broker::MessageBroker>
    );
    tokio::task::yield_now().await;
    tokio::time::sleep(Duration::from_millis(15)).await;

    let user_id = Uuid::now_v7();
    let device_id = Uuid::now_v7();
    let mut reg = hub.register_connection(make_session_info(user_id, device_id, 3, true));

    // Act
    broker
        .publish(
            BrokerTopic::SessionRevocations,
            BrokerEvent::SessionRevoked(SessionRevokedSignal {
                user_id,
                device_id,
                revoked_session_ver: 3,
                reason: "ADMIN_KICK".to_owned(),
            }),
        )
        .await
        .expect("publish revocation");

    let frame = tokio::time::timeout(Duration::from_secs(1), reg.receiver.recv())
        .await
        .expect("must not timeout")
        .expect("must receive ForceLogout frame");
    let decoded = codec::decode_envelope(&frame.bytes).expect("decode ForceLogout");

    // Assert
    assert!(frame.close_after_send);
    assert!(matches!(
        decoded.payload.body,
        Some(wire_payload::Body::ForceLogout(ref fl)) if fl.reason == "ADMIN_KICK"
    ));

    let _ = hub.initiate_drain("test_done", 1_000, 15_000, 5_000);
    let _ = tokio::time::timeout(Duration::from_secs(1), listener).await;
}

#[test]
fn slow_consumer_eviction_via_hub_broadcast_unregisters_and_frees_global_bytes() {
    // Arrange: 64 KiB per-conn cap (min clamped)
    let global = GlobalWsSendBufferBytes::new(1024 * 1024);
    let hub = WsHub::with_budgets(None, 64 * 1024, global.clone(), test_clock(), false);
    let user_id = Uuid::now_v7();
    let _reg = hub.register_connection(make_session_info(user_id, Uuid::now_v7(), 1, false));

    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::SendMessageRequest(
            proto::SendMessageRequest {
                body_text: "X".repeat(24 * 1024),
                ..proto::SendMessageRequest::default()
            },
        )),
    };

    // Act: 2 * 24 KiB = 48 KiB fits; 3rd * 24 KiB = 72 KiB > 64 KiB -> evicted!
    assert_eq!(
        hub.send_to_user(user_id, &payload, FramePriority::Normal),
        1
    );
    assert_eq!(
        hub.send_to_user(user_id, &payload, FramePriority::Normal),
        1
    );
    assert_eq!(hub.active_connections(), 1);
    assert!(global.current_bytes() > 48 * 1024);

    let third = hub.send_to_user(user_id, &payload, FramePriority::Normal);

    // Assert
    assert_eq!(third, 0);
    assert_eq!(hub.active_connections(), 0);
    assert_eq!(global.current_bytes(), 0);
}

#[test]
fn send_to_user_excluding_device_skips_excluded_and_delivers_to_siblings() {
    // Arrange
    let hub = WsHub::new(None, test_clock());
    let user_id = Uuid::now_v7();
    let other_user = Uuid::now_v7();
    let winning_dev = Uuid::now_v7();
    let sibling_dev_1 = Uuid::now_v7();
    let sibling_dev_2 = Uuid::now_v7();
    let single_dev_user = Uuid::now_v7();
    let single_dev = Uuid::now_v7();

    let mut reg_win_a = hub.register_connection(make_session_info(user_id, winning_dev, 1, false));
    let mut reg_win_b = hub.register_connection(make_session_info(user_id, winning_dev, 1, false));
    let mut reg_sib_1 =
        hub.register_connection(make_session_info(user_id, sibling_dev_1, 1, false));
    let mut reg_sib_2 = hub.register_connection(make_session_info(user_id, sibling_dev_2, 1, true));
    let mut reg_other =
        hub.register_connection(make_session_info(other_user, Uuid::now_v7(), 1, false));
    let mut reg_single =
        hub.register_connection(make_session_info(single_dev_user, single_dev, 1, false));

    let payload = proto::WirePayload {
        body: Some(wire_payload::Body::CallAnsweredElsewhere(
            proto::CallAnsweredElsewhere {
                call_id: "call-excl-1".to_owned(),
                winning_device_id: winning_dev.to_string(),
            },
        )),
    };

    // Act
    let delivered_multi =
        hub.send_to_user_excluding_device(user_id, winning_dev, &payload, FramePriority::Control);
    let delivered_single = hub.send_to_user_excluding_device(
        single_dev_user,
        single_dev,
        &payload,
        FramePriority::Control,
    );

    // Assert
    assert_eq!(delivered_multi, 2);
    assert_eq!(delivered_single, 0);
    assert!(reg_win_a.receiver.try_recv().is_none());
    assert!(reg_win_b.receiver.try_recv().is_none());
    assert!(reg_other.receiver.try_recv().is_none());
    assert!(reg_single.receiver.try_recv().is_none());

    for rx in [&mut reg_sib_1.receiver, &mut reg_sib_2.receiver] {
        let frame = rx.try_recv().expect("sibling device must receive frame");
        let decoded = codec::decode_envelope(&frame.bytes).expect("decode sibling frame");
        assert!(matches!(
            decoded.payload.body,
            Some(wire_payload::Body::CallAnsweredElsewhere(ref ae))
                if ae.call_id == "call-excl-1" && ae.winning_device_id == winning_dev.to_string()
        ));
    }
}
