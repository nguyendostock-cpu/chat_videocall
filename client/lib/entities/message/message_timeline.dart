import 'package:chat_client/shared/sdk/sdk_chat_types.dart';

/// Deduplicates messages by identity and sorts deterministically by timeline order.
List<MessageDto> mergeAndSortMessages(List<MessageDto> items) {
  final byKey = <String, MessageDto>{};
  for (final msg in items) {
    final key = msg.clientMsgId ?? msg.serverMsgId ?? 'row:${msg.localRowId}';
    byKey[key] = msg;
  }
  final result = byKey.values.toList();
  result.sort((a, b) {
    final epochCmp = a.timelineEpoch.compareTo(b.timelineEpoch);
    if (epochCmp != 0) return epochCmp;
    final aSeq = a.seqId ?? 1 << 50;
    final bSeq = b.seqId ?? 1 << 50;
    final seqCmp = aSeq.compareTo(bSeq);
    if (seqCmp != 0) return seqCmp;
    final subCmp = a.seqSubOrder.compareTo(b.seqSubOrder);
    if (subCmp != 0) return subCmp;
    return a.createdAtMs.compareTo(b.createdAtMs);
  });
  return result;
}

/// Returns a new list with the matching message marked as revoked and content scrubbed.
List<MessageDto> markMessageRevoked(
  List<MessageDto> items,
  String serverMsgId,
  int revokedAtMs,
) {
  return items.map((msg) {
    if (msg.serverMsgId != serverMsgId) return msg;
    return MessageDto(
      localRowId: msg.localRowId,
      serverMsgId: msg.serverMsgId,
      clientMsgId: msg.clientMsgId,
      conversationId: msg.conversationId,
      senderId: msg.senderId,
      msgType: msg.msgType,
      timelineEpoch: msg.timelineEpoch,
      seqId: msg.seqId,
      seqSubOrder: msg.seqSubOrder,
      replyToMsgId: msg.replyToMsgId,
      sendStatus: msg.sendStatus,
      createdAtMs: msg.createdAtMs,
      editedAtMs: msg.editedAtMs,
      revokedAtMs: revokedAtMs,
    );
  }).toList();
}

/// Returns a new list with the matching message body and edit timestamp updated.
List<MessageDto> markMessageEdited(
  List<MessageDto> items,
  String serverMsgId,
  String bodyText,
  int editedAtMs,
) {
  return items.map((msg) {
    if (msg.serverMsgId != serverMsgId) return msg;
    return _cloneMessageWith(
      msg,
      bodyText: bodyText,
      editedAtMs: editedAtMs,
    );
  }).toList();
}

/// Returns a new list with the matching outbox message transitioned to `SENDING`.
List<MessageDto> markMessageSending(List<MessageDto> items, String clientMsgId) {
  return items.map((msg) {
    if (msg.clientMsgId != clientMsgId) return msg;
    return _cloneMessageWith(msg, sendStatus: 'SENDING');
  }).toList();
}

MessageDto _cloneMessageWith(
  MessageDto msg, {
  String? bodyText,
  String? sendStatus,
  int? editedAtMs,
}) {
  return MessageDto(
    localRowId: msg.localRowId,
    serverMsgId: msg.serverMsgId,
    clientMsgId: msg.clientMsgId,
    conversationId: msg.conversationId,
    senderId: msg.senderId,
    msgType: msg.msgType,
    timelineEpoch: msg.timelineEpoch,
    seqId: msg.seqId,
    seqSubOrder: msg.seqSubOrder,
    bodyText: bodyText ?? msg.bodyText,
    mediaId: msg.mediaId,
    media: msg.media,
    replyToMsgId: msg.replyToMsgId,
    sendStatus: sendStatus ?? msg.sendStatus,
    createdAtMs: msg.createdAtMs,
    editedAtMs: editedAtMs ?? msg.editedAtMs,
    revokedAtMs: msg.revokedAtMs,
    systemEvent: msg.systemEvent,
    markerKind: msg.markerKind,
  );
}
