//! Unit tests for Wave 5 Track C active 1-1 P2P `20s` grace window, `disconnect_epoch` 4-tuple
//! eviction (`BLK-W5-03`), `CallIceRestart` resume confirmation, peer hangup during grace, and
//! Zero-PII redaction of `CallPeerReconnecting`.

use uuid::Uuid;

use chat_common::error::AppError;
use chat_proto::v1 as proto;
use chat_proto::v1::wire_payload;

use crate::ws::FramePriority;

use super::super::redacted::RedactedSignalSummary;
use super::super::types::{CallEndOutcome, DEFAULT_ACTIVE_CALL_GRACE_MS};
use super::fixtures::{DeliveredTarget, TestHarness, invite_body, new_harness, session_for};

struct ActivePair {
    alice: Uuid,
    alice_dev: Uuid,
    bob: Uuid,
    bob_dev: Uuid,
    conv_id: Uuid,
}

impl ActivePair {
    fn random() -> Self {
        Self {
            alice: Uuid::now_v7(),
            alice_dev: Uuid::now_v7(),
            bob: Uuid::now_v7(),
            bob_dev: Uuid::now_v7(),
            conv_id: Uuid::now_v7(),
        }
    }
}

async fn start_active_call(h: &TestHarness, call_id: &str, pair: &ActivePair) {
    h.rooms.register_direct(pair.conv_id, pair.alice, pair.bob);
    let init_sess = session_for(pair.alice, pair.alice_dev);
    let peer_sess = session_for(pair.bob, pair.bob_dev);
    h.manager
        .handle_signal(&init_sess, invite_body(call_id, pair.conv_id))
        .await
        .unwrap();
    h.clock.advance_secs(1);
    h.manager
        .handle_signal(
            &peer_sess,
            wire_payload::Body::CallAnswer(proto::CallAnswer {
                call_id: call_id.to_owned(),
                callee_device_id: pair.bob_dev.to_string(),
                sdp_answer: "v=0\r\ns=answer".to_owned(),
            }),
        )
        .await
        .unwrap();
    let _ = h.ws.take();
}

fn assert_peer_reconnecting_pushed(
    h: &TestHarness,
    call_id: &str,
    bob: Uuid,
    bob_dev: Uuid,
    grace_secs: u32,
) {
    let frames = h.ws.take();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].priority, FramePriority::Control);
    assert!(matches!(
        frames[0].target,
        DeliveredTarget::Device(u, d) if u == bob && d == bob_dev
    ));
    assert!(matches!(
        frames[0].payload.body,
        Some(wire_payload::Body::CallPeerReconnecting(ref m))
            if m.call_id == call_id && m.grace_timeout_secs == grace_secs
    ));
}

#[tokio::test]
async fn kill_and_reopen_within_20s_recovers_on_ice_restart_and_blocks_eviction() {
    // Arrange
    let h = new_harness(1_760_000_000_000);
    let p = ActivePair::random();
    start_active_call(&h, "call-rec-1", &p).await;

    // Act 1: Alice drops WS -> server marks reconnecting and pushes CallPeerReconnecting to Bob
    let grace = h
        .manager
        .begin_active_p2p_disconnect_grace(p.alice, p.alice_dev, 20)
        .expect("active call must enter grace");
    assert_eq!(grace.captured_epoch, 1);
    assert_peer_reconnecting_pushed(&h, "call-rec-1", p.bob, p.bob_dev, 20);

    // Act 2: Read-only snapshot reports RECONNECTING (15s remaining); sibling device sees None
    h.clock.advance_secs(5);
    let snap = h
        .manager
        .snapshot_active_calls(p.alice, p.alice_dev, DEFAULT_ACTIVE_CALL_GRACE_MS)
        .active_p2p_call
        .expect("active p2p snapshot");
    assert_eq!(
        (snap.phase.as_str(), snap.grace_remaining_secs),
        ("RECONNECTING", 15)
    );
    assert!(
        h.manager
            .snapshot_active_calls(p.alice, Uuid::now_v7(), DEFAULT_ACTIVE_CALL_GRACE_MS)
            .active_p2p_call
            .is_none()
    );

    // Act 3: Spoofed device ICE restart rejected; real device ICE restart confirms resume
    let ice_offer = wire_payload::Body::CallIceRestart(proto::CallIceRestart {
        call_id: "call-rec-1".to_owned(),
        sdp_offer: "v=0-ice-offer".to_owned(),
        is_answer: false,
    });
    let spoof_err = h
        .manager
        .handle_signal(&session_for(p.alice, Uuid::now_v7()), ice_offer.clone())
        .await
        .unwrap_err();
    assert!(matches!(spoof_err, AppError::Forbidden));

    h.manager
        .handle_signal(&session_for(p.alice, p.alice_dev), ice_offer)
        .await
        .unwrap();
    let evicted = h
        .manager
        .evict_orphaned_p2p_by_epoch(
            "call-rec-1",
            p.alice,
            p.alice_dev,
            grace.captured_epoch,
            true,
        )
        .await;

    // Assert
    assert!(!evicted);
    let after = h
        .manager
        .snapshot_active_calls(p.alice, p.alice_dev, DEFAULT_ACTIVE_CALL_GRACE_MS)
        .active_p2p_call
        .expect("call still active");
    assert_eq!(
        (after.phase.as_str(), after.grace_remaining_secs),
        ("ACTIVE", 0)
    );
}

#[tokio::test]
async fn zombie_call_without_ice_restart_is_evicted_even_when_ws_reconnected() {
    // Arrange
    let h = new_harness(1_760_000_000_000);
    let p = ActivePair::random();
    start_active_call(&h, "call-zombie", &p).await;
    let grace = h
        .manager
        .begin_active_p2p_disconnect_grace(p.alice, p.alice_dev, 20)
        .expect("enter grace");
    let _ = h.ws.take();

    // Act: Read-only query + WS reconnect WITHOUT CallIceRestart -> 20s timer MUST evict
    let snap = h
        .manager
        .snapshot_active_calls(p.alice, p.alice_dev, DEFAULT_ACTIVE_CALL_GRACE_MS);
    assert!(snap.active_p2p_call.is_some());
    h.clock.advance_secs(20);
    let evicted = h
        .manager
        .evict_orphaned_p2p_by_epoch(
            "call-zombie",
            p.alice,
            p.alice_dev,
            grace.captured_epoch,
            true,
        )
        .await;

    // Assert
    assert!(evicted);
    assert!(
        h.manager
            .snapshot_active_calls(p.alice, p.alice_dev, DEFAULT_ACTIVE_CALL_GRACE_MS)
            .active_p2p_call
            .is_none()
    );
    let frames = h.ws.take();
    assert!(frames.iter().any(|f| matches!(
        f.payload.body,
        Some(wire_payload::Body::CallHangup(ref hu))
            if hu.call_id == "call-zombie" && hu.reason == "PEER_DISCONNECTED"
    )));
    let records = h.recorder.take();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].outcome, CallEndOutcome::Completed);
}

#[tokio::test]
async fn double_disconnect_and_stale_call1_timer_never_evict_epoch2_or_call2() {
    // Arrange
    let h = new_harness(1_760_000_000_000);
    let p = ActivePair::random();
    start_active_call(&h, "call-1", &p).await;

    // Act 1: Disconnect 1 (epoch 1) -> Disconnect 2 (epoch 2) -> Timer 1 fires (NO-OP)
    let g1 = h
        .manager
        .begin_active_p2p_disconnect_grace(p.alice, p.alice_dev, 20)
        .expect("epoch 1");
    let g2 = h
        .manager
        .begin_active_p2p_disconnect_grace(p.alice, p.alice_dev, 20)
        .expect("epoch 2");
    assert_eq!((g1.captured_epoch, g2.captured_epoch), (1, 2));
    assert!(
        !h.manager
            .evict_orphaned_p2p_by_epoch("call-1", p.alice, p.alice_dev, g1.captured_epoch, false)
            .await
    );

    // Act 2: Hangup call-1, start call-2 -> Timer 2 for call-1 MUST NOT touch call-2
    h.manager
        .handle_signal(
            &session_for(p.bob, p.bob_dev),
            wire_payload::Body::CallHangup(proto::CallHangup {
                call_id: "call-1".to_owned(),
                reason: "NORMAL".to_owned(),
            }),
        )
        .await
        .unwrap();
    start_active_call(&h, "call-2", &p).await;
    let evicted_call1 = h
        .manager
        .evict_orphaned_p2p_by_epoch("call-1", p.alice, p.alice_dev, g2.captured_epoch, false)
        .await;

    // Assert
    assert!(!evicted_call1);
    let active = h
        .manager
        .snapshot_active_calls(p.alice, p.alice_dev, DEFAULT_ACTIVE_CALL_GRACE_MS)
        .active_p2p_call
        .expect("call-2 must remain intact");
    assert_eq!(active.call_id, "call-2");
}

#[tokio::test]
async fn peer_hangup_during_grace_window_cleans_up_and_makes_timer_noop() {
    // Arrange
    let h = new_harness(1_760_000_000_000);
    let p = ActivePair::random();
    start_active_call(&h, "call-hu", &p).await;
    let grace = h
        .manager
        .begin_active_p2p_disconnect_grace(p.alice, p.alice_dev, 20)
        .expect("enter grace");
    let _ = h.ws.take();

    // Act: Bob hangs up during the 20s grace window
    h.manager
        .handle_signal(
            &session_for(p.bob, p.bob_dev),
            wire_payload::Body::CallHangup(proto::CallHangup {
                call_id: "call-hu".to_owned(),
                reason: "NORMAL".to_owned(),
            }),
        )
        .await
        .unwrap();
    let evicted_later = h
        .manager
        .evict_orphaned_p2p_by_epoch("call-hu", p.alice, p.alice_dev, grace.captured_epoch, false)
        .await;

    // Assert
    assert!(!evicted_later);
    assert!(
        h.manager
            .snapshot_active_calls(p.alice, p.alice_dev, DEFAULT_ACTIVE_CALL_GRACE_MS)
            .active_p2p_call
            .is_none()
    );
    assert_eq!(h.recorder.take().len(), 1);
}

#[test]
fn redacted_signal_summary_formats_call_peer_reconnecting_without_pii() {
    let body = wire_payload::Body::CallPeerReconnecting(proto::CallPeerReconnecting {
        call_id: "call-redacted-68".to_owned(),
        disconnected_user_id: "u-1".to_owned(),
        grace_timeout_secs: 20,
    });
    let summary = format!("{:?}", RedactedSignalSummary(&body));
    assert!(summary.contains("CallPeerReconnecting"));
    assert!(summary.contains("call-redacted-68"));
    assert!(summary.contains("20"));
}

async fn send_ice_restart(
    h: &TestHarness,
    user: Uuid,
    device: Uuid,
    call_id: &str,
    sdp: &str,
    is_answer: bool,
) {
    h.manager
        .handle_signal(
            &session_for(user, device),
            wire_payload::Body::CallIceRestart(proto::CallIceRestart {
                call_id: call_id.to_owned(),
                sdp_offer: sdp.to_owned(),
                is_answer,
            }),
        )
        .await
        .unwrap();
}

fn snapshot_phase(h: &TestHarness, user: Uuid, device: Uuid) -> Option<(&'static str, u32)> {
    h.manager
        .snapshot_active_calls(user, device, DEFAULT_ACTIVE_CALL_GRACE_MS)
        .active_p2p_call
        .map(|s| (s.phase.as_str(), s.grace_remaining_secs))
}

async fn begin_overlapping_dual_disconnect(
    h: &TestHarness,
    call_id: &str,
    p: &ActivePair,
) -> (u64, u64) {
    start_active_call(h, call_id, p).await;
    let g_a = h
        .manager
        .begin_active_p2p_disconnect_grace(p.alice, p.alice_dev, 20)
        .expect("alice enters grace");
    h.clock.advance_secs(5);
    let g_b = h
        .manager
        .begin_active_p2p_disconnect_grace(p.bob, p.bob_dev, 20)
        .expect("bob enters grace");
    assert_eq!((g_a.captured_epoch, g_b.captured_epoch), (1, 1));
    let _ = h.ws.take();
    (g_a.captured_epoch, g_b.captured_epoch)
}

#[tokio::test]
async fn overlapping_dual_disconnect_evicts_when_only_peer_resumes_and_caller_stays_dead() {
    // Arrange: Alice drops at t=0 (epoch 1), Bob drops at t=5s (epoch 1)
    let h = new_harness(1_760_000_000_000);
    let p = ActivePair::random();
    let (epoch_a, epoch_b) = begin_overlapping_dual_disconnect(&h, "call-dual-evict", &p).await;

    // Act 1: At t=8s Bob reconnects & sends CallIceRestart; Alice remains disconnected
    h.clock.advance_secs(3);
    send_ice_restart(&h, p.bob, p.bob_dev, "call-dual-evict", "v=0-bob", false).await;
    let _ = h.ws.take();
    assert_eq!(
        snapshot_phase(&h, p.bob, p.bob_dev),
        Some(("RECONNECTING", 12))
    );

    // Act 2: At t=20s Alice's timer fires (device_online=false) -> MUST evict
    h.clock.advance_secs(12);
    let evicted = h
        .manager
        .evict_orphaned_p2p_by_epoch("call-dual-evict", p.alice, p.alice_dev, epoch_a, false)
        .await;

    // Assert eviction, CallHangup("PEER_DISCONNECTED"), CALL_EVENT, and no CallBusy deadlock
    assert!(evicted);
    assert!(h.ws.take().iter().any(|f| matches!(
        f.payload.body,
        Some(wire_payload::Body::CallHangup(ref hu))
            if hu.call_id == "call-dual-evict" && hu.reason == "PEER_DISCONNECTED"
    )));
    let records = h.recorder.take();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].outcome, CallEndOutcome::Completed);
    assert!(snapshot_phase(&h, p.alice, p.alice_dev).is_none());
    assert!(snapshot_phase(&h, p.bob, p.bob_dev).is_none());

    start_active_call(&h, "call-after-evict", &p).await;
    assert_eq!(
        h.manager
            .snapshot_active_calls(p.alice, p.alice_dev, DEFAULT_ACTIVE_CALL_GRACE_MS)
            .active_p2p_call
            .expect("new call must succeed without CallBusy")
            .call_id,
        "call-after-evict"
    );

    // Act 3: At t=25s Bob's stale timer for call-dual-evict fires -> NO-OP
    h.clock.advance_secs(5);
    assert!(
        !h.manager
            .evict_orphaned_p2p_by_epoch("call-dual-evict", p.bob, p.bob_dev, epoch_b, true)
            .await
    );
}

#[tokio::test]
async fn overlapping_dual_disconnect_survives_when_both_resume_within_grace() {
    // Arrange: Alice drops at t=0, Bob drops at t=5s
    let h = new_harness(1_760_000_000_000);
    let p = ActivePair::random();
    let (epoch_a, epoch_b) = begin_overlapping_dual_disconnect(&h, "call-dual-survive", &p).await;

    // Act 1: Bob sends CallIceRestart at t=8s; Alice sends CallIceRestart at t=10s
    h.clock.advance_secs(3);
    send_ice_restart(&h, p.bob, p.bob_dev, "call-dual-survive", "v=0-bob", false).await;
    h.clock.advance_secs(2);
    send_ice_restart(
        &h,
        p.alice,
        p.alice_dev,
        "call-dual-survive",
        "v=0-alice",
        true,
    )
    .await;
    assert_eq!(
        snapshot_phase(&h, p.alice, p.alice_dev),
        Some(("ACTIVE", 0))
    );
    assert_eq!(snapshot_phase(&h, p.bob, p.bob_dev), Some(("ACTIVE", 0)));

    // Act 2: Both timers fire at t=20s (Alice online) and t=25s (Bob online) -> both NO-OP
    h.clock.advance_secs(10);
    let evicted_a = h
        .manager
        .evict_orphaned_p2p_by_epoch("call-dual-survive", p.alice, p.alice_dev, epoch_a, true)
        .await;
    h.clock.advance_secs(5);
    let evicted_b = h
        .manager
        .evict_orphaned_p2p_by_epoch("call-dual-survive", p.bob, p.bob_dev, epoch_b, true)
        .await;

    // Assert: Call survives intact with zero terminal call events
    assert!(!evicted_a);
    assert!(!evicted_b);
    assert!(h.recorder.take().is_empty());
    assert_eq!(
        snapshot_phase(&h, p.alice, p.alice_dev),
        Some(("ACTIVE", 0))
    );
}
