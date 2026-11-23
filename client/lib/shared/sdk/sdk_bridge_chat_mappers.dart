import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto.dart' as frb_dto;
import 'package:chat_client/src/rust/api/dto_chat.dart' as frb_chat;

frb_chat.MemberRoleDto toFrbMemberRole(MemberRoleDto role) {
  return switch (role) {
    MemberRoleDto.owner => frb_chat.MemberRoleDto.owner,
    MemberRoleDto.admin => frb_chat.MemberRoleDto.admin,
    MemberRoleDto.member => frb_chat.MemberRoleDto.member,
  };
}

MemberRoleDto fromFrbMemberRole(frb_chat.MemberRoleDto role) {
  return switch (role) {
    frb_chat.MemberRoleDto.owner => MemberRoleDto.owner,
    frb_chat.MemberRoleDto.admin => MemberRoleDto.admin,
    frb_chat.MemberRoleDto.member => MemberRoleDto.member,
  };
}

frb_chat.PageDirectionDto toFrbPageDirection(PageDirection direction) {
  return switch (direction) {
    PageDirection.before => frb_chat.PageDirectionDto.before,
    PageDirection.after => frb_chat.PageDirectionDto.after,
  };
}

TimelineMarkerKind fromFrbTimelineMarkerKind(frb_dto.TimelineMarkerKindDto kind) {
  return switch (kind) {
    frb_dto.TimelineMarkerKindDto.syncGapExpired => TimelineMarkerKind.syncGapExpired,
    frb_dto.TimelineMarkerKindDto.epochReset => TimelineMarkerKind.epochReset,
  };
}

MediaTransferStateDto fromFrbMediaTransferState(frb_dto.MediaTransferStateDto state) {
  return switch (state) {
    frb_dto.MediaTransferStateDto.inProgress => MediaTransferStateDto.inProgress,
    frb_dto.MediaTransferStateDto.completed => MediaTransferStateDto.completed,
    frb_dto.MediaTransferStateDto.failed => MediaTransferStateDto.failed,
  };
}

MessageTypeDto fromFrbMessageType(frb_chat.MessageTypeDto msgType) {
  return switch (msgType) {
    frb_chat.MessageTypeDto.text => MessageTypeDto.text,
    frb_chat.MessageTypeDto.media => MessageTypeDto.media,
    frb_chat.MessageTypeDto.callEvent => MessageTypeDto.callEvent,
    frb_chat.MessageTypeDto.systemGroup => MessageTypeDto.systemGroup,
  };
}

ConversationSummaryDto fromFrbConversationSummary(frb_chat.ConversationSummaryDto raw) {
  final role = raw.myRole;
  return ConversationSummaryDto(
    id: raw.id,
    isGroup: raw.isGroup,
    title: raw.title,
    unreadCount: raw.unreadCount,
    lastMessageAtMs: raw.lastMessageAtMs?.toInt(),
    avatarMediaId: raw.avatarMediaId,
    myRole: role == null ? null : fromFrbMemberRole(role),
    lastMessagePreview: raw.lastMessagePreview,
    currentEpoch: raw.currentEpoch,
    serverHeadSeq: raw.serverHeadSeq.toInt(),
    lastReadSeqId: raw.lastReadSeqId.toInt(),
  );
}

ConversationMemberDto fromFrbConversationMember(frb_chat.ConversationMemberDto raw) {
  return ConversationMemberDto(
    userId: raw.userId,
    username: raw.username,
    displayName: raw.displayName,
    role: fromFrbMemberRole(raw.role),
  );
}

ConversationDetailDto fromFrbConversationDetail(frb_chat.ConversationDetailDto raw) {
  return ConversationDetailDto(
    summary: fromFrbConversationSummary(raw.summary),
    members: raw.members.map(fromFrbConversationMember).toList(),
  );
}

MediaMetadataDto fromFrbMediaMetadata(frb_chat.MediaMetadataDto raw) {
  return MediaMetadataDto(
    mediaId: raw.mediaId,
    fileName: raw.fileName,
    mimeType: raw.mimeType,
    sizeBytes: raw.sizeBytes.toInt(),
    width: raw.width,
    height: raw.height,
    hasThumbnail: raw.hasThumbnail,
  );
}

ConversationEventDto fromFrbConversationEvent(frb_chat.ConversationEventDto raw) {
  final role = raw.newRole;
  return ConversationEventDto(
    conversationId: raw.conversationId,
    eventKind: raw.eventKind,
    actorUserId: raw.actorUserId,
    targetUserId: raw.targetUserId,
    newRole: role == null ? null : fromFrbMemberRole(role),
    newTitle: raw.newTitle,
    timelineEpoch: raw.timelineEpoch,
    seqId: raw.seqId.toInt(),
  );
}

MessageDto fromFrbMessage(frb_chat.MessageDto raw) {
  final media = raw.media;
  final systemEvent = raw.systemEvent;
  final markerKind = raw.markerKind;
  return MessageDto(
    localRowId: raw.localRowid.toInt(),
    serverMsgId: raw.serverMsgId,
    clientMsgId: raw.clientMsgId,
    conversationId: raw.conversationId,
    senderId: raw.senderId,
    msgType: fromFrbMessageType(raw.msgType),
    timelineEpoch: raw.timelineEpoch,
    seqId: raw.seqId?.toInt(),
    seqSubOrder: raw.seqSubOrder,
    bodyText: raw.bodyText,
    mediaId: raw.mediaId,
    media: media == null ? null : fromFrbMediaMetadata(media),
    replyToMsgId: raw.replyToMsgId,
    sendStatus: raw.sendStatus,
    createdAtMs: raw.createdAtMs.toInt(),
    editedAtMs: raw.editedAtMs?.toInt(),
    revokedAtMs: raw.revokedAtMs?.toInt(),
    systemEvent: systemEvent == null ? null : fromFrbConversationEvent(systemEvent),
    markerKind: markerKind == null ? null : fromFrbTimelineMarkerKind(markerKind),
  );
}

FtsSearchHitDto fromFrbFtsSearchHit(frb_chat.FtsSearchHitDto raw) {
  return FtsSearchHitDto(
    localRowId: raw.localRowid.toInt(),
    conversationId: raw.conversationId,
    snippet: raw.snippet,
    createdAtMs: raw.createdAtMs.toInt(),
    serverMsgId: raw.serverMsgId,
    senderId: raw.senderId,
  );
}
