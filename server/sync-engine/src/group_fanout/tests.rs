use std::sync::Arc;

use uuid::Uuid;

use chat_proto::v1 as proto;

use super::{GroupFanoutService, InMemoryGroupFanoutStore, MAX_ONLINE_GROUP_FANOUT_MEMBERS};
use crate::broker::{BrokerEvent, BrokerTopic, InProcessBroker, MessageBroker as _};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn sample_message(conv_id: Uuid, sender_id: Uuid, seq_id: u64) -> proto::MessageItem {
    proto::MessageItem {
        server_msg_id: Uuid::now_v7().to_string(),
        client_msg_id: Uuid::now_v7().to_string(),
        conversation_id: conv_id.to_string(),
        timeline_epoch: 1,
        seq_id,
        sender_id: sender_id.to_string(),
        msg_type: proto::MessageType::Text as i32,
        body_text: "hello group".to_owned(),
        created_at_ms: 1_763_769_600_000,
        ..proto::MessageItem::default()
    }
}

#[tokio::test]
async fn group_fanout_delivers_to_50_online_members_and_identifies_offline_members() -> TestResult {
    // Arrange
    let conv_id = Uuid::now_v7();
    let sender_id = Uuid::now_v7();
    let broker = Arc::new(InProcessBroker::default());
    let store = InMemoryGroupFanoutStore::new();
    store.add_member(conv_id, sender_id, 1, 9).await;

    let mut online_subs = Vec::with_capacity(MAX_ONLINE_GROUP_FANOUT_MEMBERS);
    for _ in 0..MAX_ONLINE_GROUP_FANOUT_MEMBERS {
        let member = Uuid::now_v7();
        store.add_member(conv_id, member, 1, 9).await;
        let sub = broker.subscribe(BrokerTopic::User(member)).await?;
        online_subs.push(sub);
    }

    let offline_member = Uuid::now_v7();
    store.add_member(conv_id, offline_member, 1, 9).await;

    let service = GroupFanoutService::new(
        store,
        Arc::clone(&broker) as Arc<dyn crate::broker::MessageBroker>,
        MAX_ONLINE_GROUP_FANOUT_MEMBERS,
    );
    let msg = sample_message(conv_id, sender_id, 10);

    // Act
    let report = service.fanout_message(&msg).await?;

    // Assert
    assert_eq!(
        report.online_recipients_notified,
        MAX_ONLINE_GROUP_FANOUT_MEMBERS
    );
    assert_eq!(
        report.recipient_device_deliveries,
        MAX_ONLINE_GROUP_FANOUT_MEMBERS
    );
    assert!(
        report.offline_recipient_ids.contains(&offline_member)
            || report.deferred_recipient_ids.contains(&offline_member)
    );
    for sub in &mut online_subs {
        let received = sub
            .recv()
            .await
            .map_err(|e| format!("expected delivery: {e:?}"))?;
        assert!(matches!(
            received.event,
            BrokerEvent::MessageDelivered(ref item) if item.seq_id == 10
        ));
    }
    Ok(())
}

#[tokio::test]
async fn self_multi_device_echo_delivers_to_all_sender_devices_with_zero_unread_increment()
-> TestResult {
    // Arrange
    let conv_id = Uuid::now_v7();
    let sender_id = Uuid::now_v7();
    let peer_id = Uuid::now_v7();
    let broker = Arc::new(InProcessBroker::default());
    let store = Arc::new(InMemoryGroupFanoutStore::new());
    store.add_member(conv_id, sender_id, 1, 4).await;
    store.add_member(conv_id, peer_id, 1, 4).await;

    // Sender has 2 online devices; peer has 1 online device.
    let mut sender_dev_1 = broker.subscribe(BrokerTopic::User(sender_id)).await?;
    let mut sender_dev_2 = broker.subscribe(BrokerTopic::User(sender_id)).await?;
    let mut peer_dev = broker.subscribe(BrokerTopic::User(peer_id)).await?;

    let service = GroupFanoutService::new(
        ArcStoreAdapter(Arc::clone(&store)),
        Arc::clone(&broker) as Arc<dyn crate::broker::MessageBroker>,
        MAX_ONLINE_GROUP_FANOUT_MEMBERS,
    );
    let msg = sample_message(conv_id, sender_id, 5);

    // Act
    let report = service.fanout_message(&msg).await?;
    let echo_1 = sender_dev_1
        .recv()
        .await
        .map_err(|e| format!("echo 1 failed: {e:?}"))?;
    let echo_2 = sender_dev_2
        .recv()
        .await
        .map_err(|e| format!("echo 2 failed: {e:?}"))?;
    let peer_msg = peer_dev
        .recv()
        .await
        .map_err(|e| format!("peer recv failed: {e:?}"))?;

    let sender_unread = store.unread_count_for(conv_id, sender_id, 1, 5).await;
    let peer_unread = store.unread_count_for(conv_id, peer_id, 1, 5).await;

    // Assert
    assert!(report.sender_read_cursor_advanced);
    assert_eq!(report.self_echo_subscribers, 2);
    assert_eq!(report.online_recipients_notified, 1);
    assert_eq!(sender_unread, Some(0));
    assert_eq!(peer_unread, Some(1));
    assert!(matches!(echo_1.event, BrokerEvent::MessageDelivered(_)));
    assert!(matches!(echo_2.event, BrokerEvent::MessageDelivered(_)));
    assert!(matches!(peer_msg.event, BrokerEvent::MessageDelivered(_)));
    Ok(())
}

#[tokio::test]
async fn group_fanout_caps_online_recipients_at_50_and_defers_overflow_members() -> TestResult {
    // Arrange: 55 online recipients + 1 sender
    let conv_id = Uuid::now_v7();
    let sender_id = Uuid::now_v7();
    let broker = Arc::new(InProcessBroker::default());
    let store = InMemoryGroupFanoutStore::new();
    store.add_member(conv_id, sender_id, 1, 0).await;

    let mut keep_alive_subs = Vec::with_capacity(55);
    for _ in 0..55 {
        let member = Uuid::now_v7();
        store.add_member(conv_id, member, 1, 0).await;
        keep_alive_subs.push(broker.subscribe(BrokerTopic::User(member)).await?);
    }

    // Passing 999 must be clamped strictly to MAX_ONLINE_GROUP_FANOUT_MEMBERS (50).
    let service = GroupFanoutService::new(store, broker, 999);
    let msg = sample_message(conv_id, sender_id, 1);

    // Act
    let report = service.fanout_message(&msg).await?;
    drop(keep_alive_subs);

    // Assert
    assert_eq!(
        report.online_recipients_notified,
        MAX_ONLINE_GROUP_FANOUT_MEMBERS
    );
    assert_eq!(report.deferred_recipient_ids.len(), 5);
    Ok(())
}

#[tokio::test]
async fn group_fanout_with_skip_sender_cursor_avoids_redundant_cursor_update() -> TestResult {
    // Arrange
    let conv_id = Uuid::now_v7();
    let sender_id = Uuid::now_v7();
    let peer_id = Uuid::now_v7();
    let broker = Arc::new(InProcessBroker::default());
    let store = Arc::new(InMemoryGroupFanoutStore::new());
    store.add_member(conv_id, sender_id, 1, 0).await;
    store.add_member(conv_id, peer_id, 1, 0).await;
    let mut peer_sub = broker.subscribe(BrokerTopic::User(peer_id)).await?;

    let service = GroupFanoutService::new(
        ArcStoreAdapter(Arc::clone(&store)),
        Arc::clone(&broker) as Arc<dyn crate::broker::MessageBroker>,
        MAX_ONLINE_GROUP_FANOUT_MEMBERS,
    );
    let msg = sample_message(conv_id, sender_id, 7);

    // Act
    let report = service.fanout_message_with_options(&msg, false).await?;
    let delivered = peer_sub
        .recv()
        .await
        .map_err(|e| format!("peer recv failed: {e:?}"))?;

    // Assert: fanout still delivers, skips redundant sender cursor write
    assert!(!report.sender_read_cursor_advanced);
    assert_eq!(report.online_recipients_notified, 1);
    assert_eq!(
        store.unread_count_for(conv_id, sender_id, 1, 7).await,
        Some(7)
    );
    assert!(matches!(delivered.event, BrokerEvent::MessageDelivered(_)));
    Ok(())
}

#[derive(Debug)]
struct ArcStoreAdapter(Arc<InMemoryGroupFanoutStore>);

#[async_trait::async_trait]
impl super::GroupFanoutStore for ArcStoreAdapter {
    async fn fetch_member_ids(
        &self,
        conversation_id: Uuid,
    ) -> Result<Vec<Uuid>, chat_common::error::AppError> {
        self.0.fetch_member_ids(conversation_id).await
    }

    async fn advance_sender_read_cursor(
        &self,
        conversation_id: Uuid,
        sender_id: Uuid,
        timeline_epoch: u32,
        seq_id: u64,
    ) -> Result<(), chat_common::error::AppError> {
        self.0
            .advance_sender_read_cursor(conversation_id, sender_id, timeline_epoch, seq_id)
            .await
    }
}
