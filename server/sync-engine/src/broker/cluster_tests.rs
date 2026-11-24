use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use tokio::time::timeout;
use uuid::Uuid;

use chat_common::security::Redacted;
use chat_proto::v1 as proto;

use super::cluster_wire::{ClusterWireFrame, decode_wire_body_at, encode_wire_frame};
use super::{
    BrokerEvent, BrokerSubscription, BrokerTopic, ClusterBroker, ClusterBrokerConfig,
    MessageBroker as _, SessionRevokedSignal,
};

const VALID_CLUSTER_SECRET: &str = "cluster-mesh-secret-key-2026-0123456789abcdef";
const VALID_CLUSTER_SECRET_ALT: &str = "cluster-mesh-other-key-2026-fedcba9876543210";

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

async fn wait_until_connected(broker: &ClusterBroker, expected_peers: usize) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if broker.status().connected_peers >= expected_peers {
            return;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(
        broker.status().connected_peers >= expected_peers,
        "cluster broker {} failed to connect to {expected_peers} peers (status={:?})",
        broker.node_id(),
        broker.status()
    );
}

async fn measure_cross_node_p95_ms(
    sender: &ClusterBroker,
    receiver_sub: &mut BrokerSubscription,
    conv_id: Uuid,
    sample_count: usize,
) -> u128 {
    let topic = BrokerTopic::Conversation(conv_id);
    let mut latencies_ms = Vec::with_capacity(sample_count);
    for idx in 1..=sample_count {
        let started = Instant::now();
        let item = proto::MessageItem {
            server_msg_id: Uuid::now_v7().to_string(),
            conversation_id: conv_id.to_string(),
            timeline_epoch: 1,
            seq_id: u64::try_from(idx).unwrap(),
            ..proto::MessageItem::default()
        };
        sender
            .publish(topic, BrokerEvent::MessageDelivered(Box::new(item)))
            .await
            .unwrap();
        let received = timeout(Duration::from_secs(2), receiver_sub.recv())
            .await
            .unwrap()
            .unwrap();
        latencies_ms.push(started.elapsed().as_millis());
        assert!(matches!(received.event, BrokerEvent::MessageDelivered(_)));
    }
    latencies_ms.sort_unstable();
    latencies_ms[sample_count.saturating_mul(95) / 100]
}

#[tokio::test]
async fn cluster_broker_delivers_messages_and_session_revocations_cross_node_under_200ms_p95() {
    // Arrange
    let secret = Redacted::new(VALID_CLUSTER_SECRET.to_owned());
    let mut cfg_b = ClusterBrokerConfig::new("node-b", loopback_ephemeral(), Vec::new());
    cfg_b.shared_secret = Some(secret.clone());
    let node_b = ClusterBroker::bind(cfg_b).await.unwrap();

    let mut cfg_a =
        ClusterBrokerConfig::new("node-a", loopback_ephemeral(), vec![node_b.local_addr()]);
    cfg_a.shared_secret = Some(secret);
    let node_a = ClusterBroker::bind(cfg_a).await.unwrap();
    wait_until_connected(&node_a, 1).await;

    let conv_id = Uuid::now_v7();
    let mut sub_b_conv = node_b
        .subscribe(BrokerTopic::Conversation(conv_id))
        .await
        .unwrap();
    let mut sub_b_rev = node_b
        .subscribe(BrokerTopic::SessionRevocations)
        .await
        .unwrap();

    // Act
    let p95_ms = measure_cross_node_p95_ms(&node_a, &mut sub_b_conv, conv_id, 20).await;
    let revoked_signal = SessionRevokedSignal {
        user_id: Uuid::now_v7(),
        device_id: Uuid::now_v7(),
        revoked_session_ver: 3,
        reason: "ADMIN_KICK".to_owned(),
    };
    node_a
        .publish(
            BrokerTopic::SessionRevocations,
            BrokerEvent::SessionRevoked(revoked_signal.clone()),
        )
        .await
        .unwrap();
    let rev_msg = timeout(Duration::from_secs(2), sub_b_rev.recv())
        .await
        .unwrap()
        .unwrap();

    // Assert
    assert!(p95_ms <= 200, "expected P95 <= 200ms, got {p95_ms}ms");
    assert_eq!(rev_msg.event, BrokerEvent::SessionRevoked(revoked_signal));
    node_a.shutdown();
    node_b.shutdown();
}

#[tokio::test]
async fn cluster_broker_rejects_mismatched_hmac_secret_and_avoids_self_echo() {
    // Arrange
    let mut cfg_b = ClusterBrokerConfig::new("node-b", loopback_ephemeral(), Vec::new());
    cfg_b.shared_secret = Some(Redacted::new(VALID_CLUSTER_SECRET_ALT.to_owned()));
    let node_b = ClusterBroker::bind(cfg_b).await.unwrap();

    let mut cfg_a =
        ClusterBrokerConfig::new("node-a", loopback_ephemeral(), vec![node_b.local_addr()]);
    cfg_a.shared_secret = Some(Redacted::new(VALID_CLUSTER_SECRET.to_owned()));
    let node_a = ClusterBroker::bind(cfg_a).await.unwrap();
    wait_until_connected(&node_a, 1).await;

    let topic = BrokerTopic::User(Uuid::now_v7());
    let mut sub_b = node_b.subscribe(topic).await.unwrap();

    // Act
    node_a
        .publish(
            topic,
            BrokerEvent::Typing(proto::TypingIndicator {
                conversation_id: Uuid::now_v7().to_string(),
                user_id: Uuid::now_v7().to_string(),
                is_typing: true,
            }),
        )
        .await
        .unwrap();

    // Assert
    let recv_res = timeout(Duration::from_millis(120), sub_b.recv()).await;
    assert!(recv_res.is_err());

    node_a.shutdown();
    node_b.shutdown();
}

#[tokio::test]
async fn cluster_broker_reconnects_with_backoff_when_peer_starts_after_client() {
    // Arrange
    let probe = tokio::net::TcpListener::bind(loopback_ephemeral())
        .await
        .unwrap();
    let target_addr = probe.local_addr().unwrap();
    drop(probe);

    let mut cfg_a = ClusterBrokerConfig::new("node-a", loopback_ephemeral(), vec![target_addr]);
    cfg_a.shared_secret = Some(Redacted::new(VALID_CLUSTER_SECRET.to_owned()));
    cfg_a.initial_backoff = Duration::from_millis(20);
    cfg_a.max_backoff = Duration::from_millis(100);
    let node_a = ClusterBroker::bind(cfg_a).await.unwrap();
    assert_eq!(node_a.status().connected_peers, 0);

    // Act
    tokio::time::sleep(Duration::from_millis(45)).await;
    let mut cfg_b = ClusterBrokerConfig::new("node-b", target_addr, Vec::new());
    cfg_b.shared_secret = Some(Redacted::new(VALID_CLUSTER_SECRET.to_owned()));
    let node_b = ClusterBroker::bind(cfg_b).await.unwrap();
    wait_until_connected(&node_a, 1).await;

    let mut sub_b = node_b
        .subscribe(BrokerTopic::SessionRevocations)
        .await
        .unwrap();
    let uid = Uuid::now_v7();
    node_a
        .publish(
            BrokerTopic::SessionRevocations,
            BrokerEvent::SessionRevoked(SessionRevokedSignal {
                user_id: uid,
                device_id: Uuid::now_v7(),
                revoked_session_ver: 1,
                reason: "RECONNECT_TEST".to_owned(),
            }),
        )
        .await
        .unwrap();

    let msg = timeout(Duration::from_secs(2), sub_b.recv())
        .await
        .unwrap()
        .unwrap();

    // Assert
    assert!(matches!(
        msg.event,
        BrokerEvent::SessionRevoked(sig) if sig.user_id == uid
    ));
    node_a.shutdown();
    node_b.shutdown();
}

#[tokio::test]
async fn cluster_broker_bind_rejects_missing_short_or_placeholder_secret() {
    // Arrange
    let missing_cfg = ClusterBrokerConfig::new("node-x", loopback_ephemeral(), Vec::new());
    let mut short_cfg = ClusterBrokerConfig::new("node-x", loopback_ephemeral(), Vec::new());
    short_cfg.shared_secret = Some(Redacted::new("too-short-secret-31-bytes-12345".to_owned()));
    let mut placeholder_cfg = ClusterBrokerConfig::new("node-x", loopback_ephemeral(), Vec::new());
    placeholder_cfg.shared_secret = Some(Redacted::new(
        "CHANGE_ME_CLUSTER_SECRET_0123456789ABCDEF".to_owned(),
    ));

    // Act & Assert
    assert!(ClusterBroker::bind(missing_cfg).await.is_err());
    assert!(ClusterBroker::bind(short_cfg).await.is_err());
    assert!(ClusterBroker::bind(placeholder_cfg).await.is_err());
}

#[test]
fn cluster_wire_rejects_unsigned_frames_missing_secret_and_replay_skew() {
    // Arrange
    let secret = Redacted::new(VALID_CLUSTER_SECRET.to_owned());
    let short_secret = Redacted::new("short-secret".to_owned());
    let published_at_ms = 1_760_000_000_000_i64;
    let frame = ClusterWireFrame {
        origin_node_id: "node-a".to_owned(),
        published_at_ms,
        topic: BrokerTopic::SessionRevocations,
        event: BrokerEvent::SessionRevoked(SessionRevokedSignal {
            user_id: Uuid::now_v7(),
            device_id: Uuid::now_v7(),
            revoked_session_ver: 2,
            reason: "REPLAY_TEST".to_owned(),
        }),
    };

    // Act
    assert!(encode_wire_frame(&frame, None).is_err());
    assert!(encode_wire_frame(&frame, Some(&short_secret)).is_err());
    let framed = encode_wire_frame(&frame, Some(&secret)).unwrap();
    let signed_body = &framed[4..];

    // Strip HMAC flag and trailer to craft an unauthenticated wire frame
    let mut unsigned_body = signed_body[..signed_body.len() - 32].to_vec();
    unsigned_body[1] = 0x00;

    // Assert: missing/short secret and unsigned frames are always rejected
    assert!(decode_wire_body_at(signed_body, None, published_at_ms).is_err());
    assert!(decode_wire_body_at(signed_body, Some(&short_secret), published_at_ms).is_err());
    assert!(decode_wire_body_at(&unsigned_body, Some(&secret), published_at_ms).is_err());
    assert!(decode_wire_body_at(&unsigned_body, None, published_at_ms).is_err());

    // Assert: <= 60_000 ms accepted; > 60_000 ms (past replay or future skew) rejected
    assert!(decode_wire_body_at(signed_body, Some(&secret), published_at_ms).is_ok());
    assert!(decode_wire_body_at(signed_body, Some(&secret), published_at_ms + 60_000).is_ok());
    assert!(decode_wire_body_at(signed_body, Some(&secret), published_at_ms - 60_000).is_ok());
    assert!(decode_wire_body_at(signed_body, Some(&secret), published_at_ms + 60_001).is_err());
    assert!(decode_wire_body_at(signed_body, Some(&secret), published_at_ms - 60_001).is_err());
}
