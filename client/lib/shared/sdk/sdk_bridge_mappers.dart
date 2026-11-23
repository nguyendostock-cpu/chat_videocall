import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto.dart' as frb_dto;
import 'package:chat_client/src/rust/api/dto_auth.dart' as frb_auth;
import 'package:chat_client/src/rust/api/dto_calls.dart' as frb_calls;
import 'package:chat_client/src/rust/api/dto_chat.dart' as frb_chat;
import 'package:chat_client/src/rust/api/error.dart' as frb_err;

/// Maps all 17 canonical FRB error codes into [CoreErrorCode].
CoreErrorCode mapFrbErrorCode(frb_err.CoreErrorCode code) {
  return switch (code) {
    frb_err.CoreErrorCode.invalidInput => CoreErrorCode.invalidInput,
    frb_err.CoreErrorCode.unauthenticated => CoreErrorCode.unauthenticated,
    frb_err.CoreErrorCode.sessionRevoked => CoreErrorCode.sessionRevoked,
    frb_err.CoreErrorCode.sessionCompromised => CoreErrorCode.sessionCompromised,
    frb_err.CoreErrorCode.forbidden => CoreErrorCode.forbidden,
    frb_err.CoreErrorCode.notFound => CoreErrorCode.notFound,
    frb_err.CoreErrorCode.conflict => CoreErrorCode.conflict,
    frb_err.CoreErrorCode.rateLimited => CoreErrorCode.rateLimited,
    frb_err.CoreErrorCode.payloadTooLarge => CoreErrorCode.payloadTooLarge,
    frb_err.CoreErrorCode.quotaExceeded => CoreErrorCode.quotaExceeded,
    frb_err.CoreErrorCode.mediaExpired => CoreErrorCode.mediaExpired,
    frb_err.CoreErrorCode.syncGapExpired => CoreErrorCode.syncGapExpired,
    frb_err.CoreErrorCode.timelineEpochReset => CoreErrorCode.timelineEpochReset,
    frb_err.CoreErrorCode.upgradeRequired => CoreErrorCode.upgradeRequired,
    frb_err.CoreErrorCode.roomCapacityReached => CoreErrorCode.roomCapacityReached,
    frb_err.CoreErrorCode.serviceUnavailable => CoreErrorCode.serviceUnavailable,
    frb_err.CoreErrorCode.internal => CoreErrorCode.internal,
  };
}

/// Converts any FRB exception or unexpected failure into a structured [CoreError].
CoreError mapFrbError(Object error) {
  if (error is CoreError) {
    return error;
  }
  if (error is frb_err.CoreError) {
    return CoreError(
      code: mapFrbErrorCode(error.code),
      isRetryable: error.isRetryable,
      retryAfterMs: error.retryAfterMs?.toInt(),
      userHintKey: error.userHintKey,
    );
  }
  return const CoreError(
    code: CoreErrorCode.internal,
    isRetryable: false,
    userHintKey: L10nKeys.errorInternal,
  );
}

frb_dto.ClientPlatform toFrbPlatform(ClientPlatform platform) {
  return switch (platform) {
    ClientPlatform.windows => frb_dto.ClientPlatform.windows,
    ClientPlatform.macos => frb_dto.ClientPlatform.macos,
    ClientPlatform.linux => frb_dto.ClientPlatform.linux,
    ClientPlatform.android => frb_dto.ClientPlatform.android,
    ClientPlatform.ios => frb_dto.ClientPlatform.ios,
  };
}

ClientPlatform fromFrbPlatform(frb_dto.ClientPlatform platform) {
  return switch (platform) {
    frb_dto.ClientPlatform.windows => ClientPlatform.windows,
    frb_dto.ClientPlatform.macos => ClientPlatform.macos,
    frb_dto.ClientPlatform.linux => ClientPlatform.linux,
    frb_dto.ClientPlatform.android => ClientPlatform.android,
    frb_dto.ClientPlatform.ios => ClientPlatform.ios,
  };
}

frb_dto.AppLifecyclePhase toFrbLifecyclePhase(AppLifecyclePhase phase) {
  return switch (phase) {
    AppLifecyclePhase.foreground => frb_dto.AppLifecyclePhase.foreground,
    AppLifecyclePhase.background => frb_dto.AppLifecyclePhase.background,
    AppLifecyclePhase.detached => frb_dto.AppLifecyclePhase.detached,
  };
}

frb_dto.NetworkStatus toFrbNetworkStatus(NetworkStatus status) {
  return switch (status) {
    NetworkStatus.online => frb_dto.NetworkStatus.online,
    NetworkStatus.offline => frb_dto.NetworkStatus.offline,
  };
}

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

frb_auth.InviteTypeDto toFrbInviteType(InviteTypeDto inviteType) {
  return switch (inviteType) {
    InviteTypeDto.directContact => frb_auth.InviteTypeDto.directContact,
    InviteTypeDto.groupJoin => frb_auth.InviteTypeDto.groupJoin,
  };
}

InviteTypeDto fromFrbInviteType(frb_auth.InviteTypeDto inviteType) {
  return switch (inviteType) {
    frb_auth.InviteTypeDto.directContact => InviteTypeDto.directContact,
    frb_auth.InviteTypeDto.groupJoin => InviteTypeDto.groupJoin,
  };
}

frb_chat.PageDirectionDto toFrbPageDirection(PageDirection direction) {
  return switch (direction) {
    PageDirection.before => frb_chat.PageDirectionDto.before,
    PageDirection.after => frb_chat.PageDirectionDto.after,
  };
}

ConnectionStateDto fromFrbConnectionState(frb_dto.ConnectionStateDto state) {
  return switch (state) {
    frb_dto.ConnectionStateDto.connecting => ConnectionStateDto.connecting,
    frb_dto.ConnectionStateDto.connected => ConnectionStateDto.connected,
    frb_dto.ConnectionStateDto.offline => ConnectionStateDto.offline,
    frb_dto.ConnectionStateDto.draining => ConnectionStateDto.draining,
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

frb_dto.CoreInitConfig toFrbInitConfig(CoreInitConfig config) {
  return frb_dto.CoreInitConfig(
    dbDirPath: config.dbDirPath,
    mediaCacheDirPath: config.mediaCacheDirPath,
    serverBaseUrl: config.serverBaseUrl,
    wsUrl: config.wsUrl,
    platform: toFrbPlatform(config.platform),
    appVersion: config.appVersion,
    deviceName: config.deviceName,
    mobileDbKeyHex: config.mobileDbKeyHex,
  );
}

MaintenanceReportDto fromFrbMaintenanceReport(frb_dto.MaintenanceReportDto raw) {
  return MaintenanceReportDto(
    reclaimedBytes: raw.reclaimedBytes.toInt(),
    walCheckpointed: raw.walCheckpointed,
  );
}

AuthConfigDto fromFrbAuthConfig(frb_auth.AuthConfigDto raw) {
  return AuthConfigDto(
    allowPublicSignup: raw.allowPublicSignup,
    maxAttachmentBytes: raw.maxAttachmentBytes.toInt(),
    maxTextBytes: raw.maxTextBytes,
  );
}

UserProfileDto fromFrbUserProfile(frb_auth.UserProfileDto raw) {
  return UserProfileDto(
    id: raw.id,
    username: raw.username,
    displayName: raw.displayName,
    email: raw.email,
    avatarMediaId: raw.avatarMediaId,
  );
}

AuthSessionDto fromFrbAuthSession(frb_auth.AuthSessionDto raw) {
  return AuthSessionDto(
    user: fromFrbUserProfile(raw.user),
    deviceId: raw.deviceId,
  );
}

DeviceDto fromFrbDevice(frb_auth.DeviceDto raw) {
  return DeviceDto(
    deviceId: raw.deviceId,
    deviceName: raw.deviceName,
    platform: fromFrbPlatform(raw.platform),
    appVersion: raw.appVersion,
    lastSeenAtMs: raw.lastSeenAtMs.toInt(),
    isCurrent: raw.isCurrent,
  );
}

BlockedUserDto fromFrbBlockedUser(frb_auth.BlockedUserDto raw) {
  return BlockedUserDto(
    userId: raw.userId,
    username: raw.username,
    displayName: raw.displayName,
    blockedAtMs: raw.blockedAtMs.toInt(),
  );
}

InviteDto fromFrbInvite(frb_auth.InviteDto raw) {
  return InviteDto(
    code: raw.code,
    inviteType: fromFrbInviteType(raw.inviteType),
    conversationId: raw.conversationId,
    expiresAtMs: raw.expiresAtMs.toInt(),
  );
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

frb_calls.CallMediaKindDto toFrbCallMediaKind(CallMediaKindDto kind) {
  return switch (kind) {
    CallMediaKindDto.audio => frb_calls.CallMediaKindDto.audio,
    CallMediaKindDto.video => frb_calls.CallMediaKindDto.video,
  };
}

frb_calls.CallMediaStateDto toFrbCallMediaState(CallMediaStateDto state) {
  return frb_calls.CallMediaStateDto(
    micMuted: state.micMuted,
    cameraEnabled: state.cameraEnabled,
    screenShareActive: state.screenShareActive,
    audioFirstFallbackActive: state.audioFirstFallbackActive,
  );
}

frb_calls.IceCandidateDto toFrbIceCandidate(IceCandidateDto candidate) {
  return frb_calls.IceCandidateDto(
    candidate: candidate.candidate,
    sdpMid: candidate.sdpMid,
    sdpMlineIndex: candidate.sdpMlineIndex,
  );
}

IceServerDto fromFrbIceServer(frb_calls.IceServerDto raw) {
  return IceServerDto(
    urls: List<String>.unmodifiable(raw.urls),
    username: raw.username,
    credential: raw.credential,
  );
}

IceServersConfigDto fromFrbIceServersConfig(frb_calls.IceServersConfigDto raw) {
  return IceServersConfigDto(
    ttlSecs: raw.ttlSecs.toInt(),
    iceServers: raw.iceServers.map(fromFrbIceServer).toList(),
  );
}

CallSignalEventDto fromFrbCallSignalEvent(frb_calls.CallSignalEventDto raw) {
  return CallSignalEventDto(
    callId: raw.callId,
    eventType: raw.eventType,
    payloadJson: raw.payloadJson,
  );
}

frb_auth.AbuseReportInput toFrbAbuseReportInput(AbuseReportInputDto input) {
  return frb_auth.AbuseReportInput(
    targetUserId: input.targetUserId,
    conversationId: input.conversationId,
    messageId: input.messageId,
    reasonCode: input.reasonCode,
    details: input.details,
  );
}
