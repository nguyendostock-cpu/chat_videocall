use std::sync::Arc;

use chrono::{TimeZone, Utc};
use uuid::Uuid;

use chat_common::clock::FixedClock;
use chat_proto::v1 as proto;

use super::{
    BrokerEvent, BrokerRecvError, BrokerTopic, InProcessBroker, MAX_TOPIC_CAPACITY,
    MIN_TOPIC_CAPACITY, MessageBroker as _, SessionRevokedSignal,
};

#[tokio::test]
async fn in_process_broker_delivers_events_to_all_subscribers_on_topic() {
    // Arrange
    let fixed_time = Utc.with_ymd_and_hms(2026, 11, 22, 10, 0, 0).unwrap();
    let clock = Arc::new(FixedClock::new(fixed_time));
    let broker = InProcessBroker::with_clock(64, clock);
    let conv_id = Uuid::now_v7();
    let topic = BrokerTopic::Conversation(conv_id);
    let mut sub_a = broker.subscribe(topic).await.unwrap();
    let mut sub_b = broker.subscribe(topic).await.unwrap();

    let item = proto::MessageItem {
        server_msg_id: Uuid::now_v7().to_string(),
        conversation_id: conv_id.to_string(),
        timeline_epoch: 1,
        seq_id: 7,
        ..proto::MessageItem::default()
    };

    // Act
    let count = broker
        .publish(topic, BrokerEvent::MessageDelivered(Box::new(item.clone())))
        .await
        .unwrap();
    let msg_a = sub_a.recv().await.unwrap();
    let msg_b = sub_b.recv().await.unwrap();

    // Assert
    assert_eq!(count, 2);
    assert_eq!(msg_a.published_at_ms, fixed_time.timestamp_millis());
    assert_eq!(
        msg_a.event,
        BrokerEvent::MessageDelivered(Box::new(item.clone()))
    );
    assert_eq!(msg_b.event, BrokerEvent::MessageDelivered(Box::new(item)));
}

#[tokio::test]
async fn in_process_broker_surfaces_lagged_error_when_bounded_capacity_exceeded() {
    // Arrange
    let broker = InProcessBroker::new(MIN_TOPIC_CAPACITY);
    let topic = BrokerTopic::SessionRevocations;
    let mut slow_sub = broker.subscribe(topic).await.unwrap();

    // Act: push more events than bounded capacity without draining
    for idx in 0..(MIN_TOPIC_CAPACITY + 5) {
        let signal = SessionRevokedSignal {
            user_id: Uuid::now_v7(),
            device_id: Uuid::now_v7(),
            revoked_session_ver: u32::try_from(idx + 1).unwrap(),
            reason: "USER_REVOKED".to_owned(),
        };
        broker
            .publish(topic, BrokerEvent::SessionRevoked(signal))
            .await
            .unwrap();
    }
    let recv_result = slow_sub.recv().await;

    // Assert
    assert_eq!(recv_result, Err(BrokerRecvError::Lagged { skipped: 5 }));
}

#[tokio::test]
async fn in_process_broker_clamps_capacity_and_prunes_idle_topics() {
    // Arrange
    let broker_small = InProcessBroker::new(1);
    let broker_huge = InProcessBroker::new(1_000_000);
    let conv_id = Uuid::now_v7();
    let topic = BrokerTopic::Conversation(conv_id);

    // Act
    let sub = broker_small.subscribe(topic).await.unwrap();
    assert_eq!(broker_small.active_topic_count(), 1);
    drop(sub);
    let zero_delivered = broker_small
        .publish(
            topic,
            BrokerEvent::Typing(proto::TypingIndicator {
                conversation_id: conv_id.to_string(),
                user_id: Uuid::now_v7().to_string(),
                is_typing: true,
            }),
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(broker_small.topic_capacity(), MIN_TOPIC_CAPACITY);
    assert_eq!(broker_huge.topic_capacity(), MAX_TOPIC_CAPACITY);
    assert_eq!(zero_delivered, 0);
    assert_eq!(broker_small.active_topic_count(), 0);
}

#[tokio::test]
async fn in_process_broker_prune_idle_topics_reclaims_unreferenced_entries() {
    // Arrange
    let broker = InProcessBroker::default();
    let topic_live = BrokerTopic::User(Uuid::now_v7());
    let topic_dead = BrokerTopic::User(Uuid::now_v7());
    let _keep_alive = broker.subscribe(topic_live).await.unwrap();
    let dropped = broker.subscribe(topic_dead).await.unwrap();
    drop(dropped);

    // Act
    let pruned = broker.prune_idle_topics();

    // Assert
    assert_eq!(pruned, 1);
    assert_eq!(broker.active_topic_count(), 1);
}
