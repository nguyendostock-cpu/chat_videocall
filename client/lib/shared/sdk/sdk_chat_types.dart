import 'package:chat_client/shared/sdk/sdk_types.dart';

class ConversationSummaryDto {
  const ConversationSummaryDto({
    required this.id,
    required this.isGroup,
    required this.title,
    required this.unreadCount,
    this.lastMessageAtMs,
    this.avatarMediaId,
    this.myRole,
    this.lastMessagePreview,
    this.currentEpoch = 1,
    this.serverHeadSeq = 0,
    this.lastReadSeqId = 0,
  });

  final String id;
  final bool isGroup;
  final String title;
  final int unreadCount;
  final int? lastMessageAtMs;
  final String? avatarMediaId;
  final MemberRoleDto? myRole;
  final String? lastMessagePreview;
  final int currentEpoch;
  final int serverHeadSeq;
  final int lastReadSeqId;
}

class ConversationMemberDto {
  const ConversationMemberDto({
    required this.userId,
    required this.username,
    required this.displayName,
    required this.role,
  });

  final String userId;
  final String username;
  final String displayName;
  final MemberRoleDto role;
}

class ConversationDetailDto {
  const ConversationDetailDto({
    required this.summary,
    required this.members,
  });

  final ConversationSummaryDto summary;
  final List<ConversationMemberDto> members;
}

class MediaMetadataDto {
  const MediaMetadataDto({
    required this.mediaId,
    required this.fileName,
    required this.mimeType,
    required this.sizeBytes,
    this.width = 0,
    this.height = 0,
    this.hasThumbnail = false,
  });

  final String mediaId;
  final String fileName;
  final String mimeType;
  final int sizeBytes;
  final int width;
  final int height;
  final bool hasThumbnail;
}

class ConversationEventDto {
  const ConversationEventDto({
    required this.conversationId,
    required this.eventKind,
    required this.actorUserId,
    required this.targetUserId,
    required this.timelineEpoch,
    required this.seqId,
    this.newRole,
    this.newTitle,
  });

  final String conversationId;
  final String eventKind;
  final String actorUserId;
  final String targetUserId;
  final MemberRoleDto? newRole;
  final String? newTitle;
  final int timelineEpoch;
  final int seqId;
}

class MessageDto {
  const MessageDto({
    required this.localRowId,
    required this.conversationId,
    required this.senderId,
    required this.sendStatus,
    required this.createdAtMs,
    this.serverMsgId,
    this.clientMsgId,
    this.msgType = MessageTypeDto.text,
    this.timelineEpoch = 1,
    this.seqId,
    this.seqSubOrder = 0,
    this.bodyText,
    this.mediaId,
    this.media,
    this.replyToMsgId,
    this.editedAtMs,
    this.revokedAtMs,
    this.systemEvent,
    this.markerKind,
  });

  final int localRowId;
  final String? serverMsgId;
  final String? clientMsgId;
  final String conversationId;
  final String senderId;
  final MessageTypeDto msgType;
  final int timelineEpoch;
  final int? seqId;
  final int seqSubOrder;
  final String? bodyText;
  final String? mediaId;
  final MediaMetadataDto? media;
  final String? replyToMsgId;
  final String sendStatus;
  final int createdAtMs;
  final int? editedAtMs;
  final int? revokedAtMs;
  final ConversationEventDto? systemEvent;
  final TimelineMarkerKind? markerKind;
}

class FtsSearchHitDto {
  const FtsSearchHitDto({
    required this.localRowId,
    required this.conversationId,
    required this.snippet,
    required this.createdAtMs,
    this.serverMsgId,
    this.senderId,
  });

  final int localRowId;
  final String conversationId;
  final String snippet;
  final int createdAtMs;
  final String? serverMsgId;
  final String? senderId;
}

class MaintenanceReportDto {
  const MaintenanceReportDto({
    required this.reclaimedBytes,
    required this.walCheckpointed,
  });

  final int reclaimedBytes;
  final bool walCheckpointed;
}
