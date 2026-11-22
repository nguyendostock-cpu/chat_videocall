import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';

/// Reactive events pushed from `core-sdk` to Flutter via FRB stream.
sealed class CoreEvent {
  const CoreEvent();
}

class ConnectionStateChangedEvent extends CoreEvent {
  const ConnectionStateChangedEvent({required this.state});
  final ConnectionStateDto state;
}

class ForceLoggedOutEvent extends CoreEvent {
  const ForceLoggedOutEvent({
    required this.code,
    required this.userHintKey,
  });
  final CoreErrorCode code;
  final String userHintKey;
}

class ConversationUpsertedEvent extends CoreEvent {
  const ConversationUpsertedEvent({required this.conversation});
  final ConversationSummaryDto conversation;
}

class ConversationRemovedEvent extends CoreEvent {
  const ConversationRemovedEvent({required this.conversationId});
  final String conversationId;
}

class ConversationMembersChangedEvent extends CoreEvent {
  const ConversationMembersChangedEvent({required this.conversationId});
  final String conversationId;
}

class MessageUpsertedEvent extends CoreEvent {
  const MessageUpsertedEvent({required this.message});
  final MessageDto message;
}

class MessageRevokedEvent extends CoreEvent {
  const MessageRevokedEvent({
    required this.conversationId,
    required this.serverMsgId,
  });
  final String conversationId;
  final String serverMsgId;
}

class TimelineMarkerInsertedEvent extends CoreEvent {
  const TimelineMarkerInsertedEvent({
    required this.conversationId,
    required this.kind,
  });
  final String conversationId;
  final TimelineMarkerKind kind;
}

class ReadReceiptUpdatedEvent extends CoreEvent {
  const ReadReceiptUpdatedEvent({
    required this.conversationId,
    required this.userId,
    required this.lastReadSeqId,
  });
  final String conversationId;
  final String userId;
  final int lastReadSeqId;
}

class MediaTransferProgressEvent extends CoreEvent {
  const MediaTransferProgressEvent({
    required this.mediaId,
    required this.transferredBytes,
    required this.totalBytes,
    required this.state,
    this.localPath,
  });
  final String mediaId;
  final int transferredBytes;
  final int totalBytes;
  final MediaTransferStateDto state;
  final String? localPath;
}
