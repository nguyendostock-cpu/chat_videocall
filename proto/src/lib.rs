//! Shared Protobuf v3 wire contract for Server and Client `core-sdk`.

/// Protocol v1 generated types (`package chat.v1`).
#[allow(clippy::all, clippy::pedantic, unreachable_pub)]
pub mod v1 {
    include!(concat!(env!("OUT_DIR"), "/chat.v1.rs"));
}

#[cfg(test)]
mod tests {
    use prost::Message as _;

    use super::v1::{
        EditMessageRequest, ErrorCode, MessageItem, RevokeMessageRequest, RoomWatermark,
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
}
