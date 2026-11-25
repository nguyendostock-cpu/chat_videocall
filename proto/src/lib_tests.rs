use prost::Message as _;

use super::v1::{
    CallPeerReconnecting, ClientHello, EditMessageRequest, ErrorCode, MessageItem,
    RevokeMessageRequest, RoomWatermark, SendMessageRequest, SfuControlAction, SfuControlRequest,
    SyncWatermarksRequest, SyncWatermarksResponse, WireEnvelope, WirePayload, wire_envelope,
    wire_payload,
};

#[test]
fn wire_envelope_roundtrip_preserves_sync_fields() {
    // Arrange
    let req = SyncWatermarksRequest {
        rooms: vec![RoomWatermark {
            conversation_id: "conv-1".to_owned(),
            client_epoch: 1,
            local_last_seq: 42,
        }],
        last_tombstone_id: 99,
        inline_delta_threshold: 20,
        last_edit_cursor_ms: 1_700_000_000_000,
    };
    let env = WireEnvelope {
        correlation_id: 7,
        sent_at_ms: 1_700_000_001_000,
        transport: Some(wire_envelope::Transport::Payload(WirePayload {
            body: Some(wire_payload::Body::SyncWatermarksRequest(req)),
        })),
    };

    // Act
    let encoded = env.encode_to_vec();
    let decoded = WireEnvelope::decode(encoded.as_slice()).expect("decode must succeed");

    // Assert
    assert_eq!(decoded.correlation_id, 7);
    assert!(matches!(
        decoded.transport,
        Some(wire_envelope::Transport::Payload(WirePayload {
            body: Some(wire_payload::Body::SyncWatermarksRequest(ref inner)),
        })) if inner.last_tombstone_id == 99
            && inner.last_edit_cursor_ms == 1_700_000_000_000
            && inner.rooms.len() == 1
    ));
}

#[test]
fn edit_revoke_and_response_contain_partition_and_sync_fields() {
    // Arrange
    let edit = EditMessageRequest {
        conversation_id: "c1".to_owned(),
        server_msg_id: "m1".to_owned(),
        original_created_at_ms: 1_700_000_000_000,
        new_body_text: "updated".to_owned(),
        timeline_epoch: 2,
        seq_id: 15,
    };
    let revoke = RevokeMessageRequest {
        conversation_id: "c1".to_owned(),
        server_msg_id: "m1".to_owned(),
        original_created_at_ms: 1_700_000_000_000,
        timeline_epoch: 2,
        seq_id: 15,
    };
    let resp = SyncWatermarksResponse {
        statuses: vec![],
        tombstones: vec![],
        server_tombstone_id: 12,
        discovered_conversation_ids: vec!["c2".to_owned()],
        removed_conversation_ids: vec!["c3".to_owned()],
        edited_messages: vec![MessageItem::default()],
        server_edit_cursor_ms: 1_700_000_005_000,
    };

    // Act & Assert
    assert_eq!(edit.timeline_epoch, 2);
    assert_eq!(edit.seq_id, 15);
    assert_eq!(revoke.timeline_epoch, 2);
    assert_eq!(revoke.seq_id, 15);
    assert_eq!(resp.removed_conversation_ids, vec!["c3"]);
    assert_eq!(resp.edited_messages.len(), 1);
    assert_eq!(ErrorCode::Internal as i32, 17);
}

#[test]
fn phase4_close_producer_e2ee_and_capabilities_preserve_v1_wire_contract() {
    // Arrange
    let hello = ClientHello {
        protocol_version: 1,
        access_token: "token".to_owned(),
        device_id: "dev-1".to_owned(),
        platform: 1,
        app_version: "0.1.0".to_owned(),
        supports_zstd: true,
        capabilities: vec![
            "E2EE_V1".to_owned(),
            "QUIC_WEBTRANSPORT".to_owned(),
            "SMART_HEARTBEAT".to_owned(),
        ],
    };
    let sfu_req = SfuControlRequest {
        room_id: "sfu-room-1".to_owned(),
        action: "CLOSE_PRODUCER".to_owned(),
        call_join_token: String::new(),
        json_params: br#"{"producer_id":"p-1"}"#.to_vec(),
    };
    let send_e2ee = SendMessageRequest {
        conversation_id: "conv-1".to_owned(),
        client_msg_id: "msg-1".to_owned(),
        msg_type: 1,
        body_text: String::new(),
        media_id: String::new(),
        reply_to_msg_id: String::new(),
        e2ee_ciphertext: vec![0xAA, 0xBB, 0xCC],
    };

    // Act
    let encoded = sfu_req.encode_to_vec();
    let decoded = SfuControlRequest::decode(encoded.as_slice()).expect("decode must succeed");

    // Assert
    assert_eq!(hello.protocol_version, 1);
    assert_eq!(hello.capabilities.len(), 3);
    assert_eq!(SfuControlAction::CloseProducer as i32, 10);
    assert_eq!(
        SfuControlAction::CloseProducer.as_str_name(),
        "SFU_CONTROL_ACTION_CLOSE_PRODUCER"
    );
    assert_eq!(
        SfuControlAction::from_str_name("SFU_CONTROL_ACTION_CLOSE_PRODUCER"),
        Some(SfuControlAction::CloseProducer)
    );
    assert_eq!(decoded.action, "CLOSE_PRODUCER");
    assert_eq!(send_e2ee.e2ee_ciphertext, vec![0xAA, 0xBB, 0xCC]);
}

#[test]
fn call_peer_reconnecting_tag_68_roundtrip_preserves_fields() {
    // Arrange
    let msg = CallPeerReconnecting {
        call_id: "call-rec-68".to_owned(),
        disconnected_user_id: "019a0c8b-4f10-7b2a-8c3d-5f6a7b8c9d0e".to_owned(),
        grace_timeout_secs: 20,
    };
    let payload = WirePayload {
        body: Some(wire_payload::Body::CallPeerReconnecting(msg.clone())),
    };
    let env = WireEnvelope {
        correlation_id: 0,
        sent_at_ms: 1_760_000_000_123,
        transport: Some(wire_envelope::Transport::Payload(payload.clone())),
    };

    // Act
    let encoded_payload = payload.encode_to_vec();
    let encoded_env = env.encode_to_vec();
    let decoded_env = WireEnvelope::decode(encoded_env.as_slice()).expect("decode must succeed");

    // Assert: Proto3 field tag 68 wire key = (68 << 3) | 2 = 546 -> varint [0xA2, 0x04]
    assert_eq!(&encoded_payload[..2], &[0xA2, 0x04]);
    assert_eq!(decoded_env.sent_at_ms, 1_760_000_000_123);
    assert!(matches!(
        decoded_env.transport,
        Some(wire_envelope::Transport::Payload(WirePayload {
            body: Some(wire_payload::Body::CallPeerReconnecting(ref inner)),
        })) if *inner == msg
    ));
}
