import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto.dart' as frb_dto;
import 'package:chat_client/src/rust/api/dto_auth.dart' as frb_auth;
import 'package:chat_client/src/rust/api/dto_calls.dart' as frb_calls;
import 'package:chat_client/src/rust/api/error.dart' as frb_err;

export 'package:chat_client/shared/sdk/sdk_bridge_chat_mappers.dart';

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

ConnectionStateDto fromFrbConnectionState(frb_dto.ConnectionStateDto state) {
  return switch (state) {
    frb_dto.ConnectionStateDto.connecting => ConnectionStateDto.connecting,
    frb_dto.ConnectionStateDto.connected => ConnectionStateDto.connected,
    frb_dto.ConnectionStateDto.offline => ConnectionStateDto.offline,
    frb_dto.ConnectionStateDto.draining => ConnectionStateDto.draining,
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
