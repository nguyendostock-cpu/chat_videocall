import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;

/// Incoming Phase 2/3 call signaling notification forwarded from `CoreEventEnvelope`.
class CallSignalNotification {
  const CallSignalNotification({
    required this.callId,
    required this.eventType,
    required this.payloadJson,
  });

  final String callId;
  final String eventType;
  final String payloadJson;
}

/// Incoming Phase 3 SFU event notification forwarded from `CoreEventEnvelope`.
class SfuEventNotification {
  const SfuEventNotification({
    required this.roomId,
    required this.eventType,
    required this.jsonPayload,
    this.peerUserId = '',
  });

  final String roomId;
  final String eventType;
  final String peerUserId;
  final String jsonPayload;
}

/// Maps all 13 FRB [frb_events.CoreEventKind] envelopes into [CoreEvent] or platform callbacks.
///
/// Returns a [CoreEvent] for the 10 UI-facing event kinds and `null` for the 3 platform/Phase 2-3
/// side-channel kinds (`callSignalReceived`, `sfuEventReceived`, `secretStoreSaveRequested`) after
/// invoking any registered handler callback.
CoreEvent? mapFrbEventEnvelope(
  frb_events.CoreEventEnvelope envelope, {
  void Function(String? refreshToken)? onSecretStoreSaveRequested,
  void Function(CallSignalNotification event)? onCallSignalReceived,
  void Function(SfuEventNotification event)? onSfuEventReceived,
}) {
  switch (envelope.kind) {
    case frb_events.CoreEventKind.connectionStateChanged:
      final state = envelope.state;
      return ConnectionStateChangedEvent(
        state: state == null ? ConnectionStateDto.offline : fromFrbConnectionState(state),
      );
    case frb_events.CoreEventKind.forceLoggedOut:
      final errCode = envelope.errorCode;
      return ForceLoggedOutEvent(
        code: errCode == null ? CoreErrorCode.sessionRevoked : mapFrbErrorCode(errCode),
        userHintKey: envelope.userHintKey ?? L10nKeys.errorSessionRevoked,
      );
    case frb_events.CoreEventKind.conversationUpserted:
      final conv = envelope.conversation;
      if (conv == null) {
        return null;
      }
      return ConversationUpsertedEvent(conversation: fromFrbConversationSummary(conv));
    case frb_events.CoreEventKind.conversationRemoved:
      return ConversationRemovedEvent(conversationId: envelope.conversationId ?? '');
    case frb_events.CoreEventKind.conversationMembersChanged:
      return ConversationMembersChangedEvent(conversationId: envelope.conversationId ?? '');
    case frb_events.CoreEventKind.messageUpserted:
      final msg = envelope.message;
      if (msg == null) {
        return null;
      }
      return MessageUpsertedEvent(message: fromFrbMessage(msg));
    case frb_events.CoreEventKind.messageRevoked:
      return MessageRevokedEvent(
        conversationId: envelope.conversationId ?? '',
        serverMsgId: envelope.serverMsgId ?? '',
      );
    case frb_events.CoreEventKind.timelineMarkerInserted:
      final markerKind = envelope.markerKind;
      return TimelineMarkerInsertedEvent(
        conversationId: envelope.conversationId ?? '',
        kind: markerKind == null
            ? TimelineMarkerKind.syncGapExpired
            : fromFrbTimelineMarkerKind(markerKind),
      );
    case frb_events.CoreEventKind.readReceiptUpdated:
      return ReadReceiptUpdatedEvent(
        conversationId: envelope.conversationId ?? '',
        userId: envelope.userId ?? '',
        lastReadSeqId: envelope.lastReadSeqId?.toInt() ?? 0,
      );
    case frb_events.CoreEventKind.mediaTransferProgress:
      final transferState = envelope.transferState;
      return MediaTransferProgressEvent(
        mediaId: envelope.mediaId ?? '',
        transferredBytes: envelope.transferredBytes?.toInt() ?? 0,
        totalBytes: envelope.totalBytes?.toInt() ?? 0,
        state: transferState == null
            ? MediaTransferStateDto.inProgress
            : fromFrbMediaTransferState(transferState),
        localPath: envelope.localPath,
      );
    case frb_events.CoreEventKind.callSignalReceived:
      final callEvent = envelope.callEvent;
      if (callEvent != null) {
        onCallSignalReceived?.call(
          CallSignalNotification(
            callId: callEvent.callId,
            eventType: callEvent.eventType,
            payloadJson: callEvent.payloadJson,
          ),
        );
      }
      return null;
    case frb_events.CoreEventKind.sfuEventReceived:
      onSfuEventReceived?.call(
        SfuEventNotification(
          roomId: envelope.roomId ?? '',
          eventType: envelope.sfuEventType ?? '',
          peerUserId: envelope.sfuPeerUserId ?? '',
          jsonPayload: envelope.sfuJsonPayload ?? '{}',
        ),
      );
      return null;
    case frb_events.CoreEventKind.secretStoreSaveRequested:
      onSecretStoreSaveRequested?.call(envelope.refreshToken);
      return null;
  }
}
