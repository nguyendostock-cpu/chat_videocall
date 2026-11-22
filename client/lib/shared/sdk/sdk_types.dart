enum ClientPlatform {
  windows,
  macos,
  linux,
  android,
  ios,
}

enum AppLifecyclePhase {
  foreground,
  background,
  detached,
}

enum NetworkStatus {
  online,
  offline,
}

enum MemberRoleDto {
  owner,
  admin,
  member,
}

enum InviteTypeDto {
  directContact,
  groupJoin,
}

enum PageDirection {
  before,
  after,
}

enum ConnectionStateDto {
  connecting,
  connected,
  offline,
  draining,
}

enum TimelineMarkerKind {
  syncGapExpired,
  epochReset,
}

enum MediaTransferStateDto {
  inProgress,
  completed,
  failed,
}

enum MessageTypeDto {
  text,
  media,
  callEvent,
  systemGroup,
}

class CoreInitConfig {
  const CoreInitConfig({
    required this.dbDirPath,
    required this.mediaCacheDirPath,
    required this.serverBaseUrl,
    required this.wsUrl,
    required this.platform,
    required this.appVersion,
    required this.deviceName,
    this.mobileDbKeyHex,
  });

  final String dbDirPath;
  final String mediaCacheDirPath;
  final String serverBaseUrl;
  final String wsUrl;
  final ClientPlatform platform;
  final String appVersion;
  final String deviceName;
  final String? mobileDbKeyHex;
}

class AuthConfigDto {
  const AuthConfigDto({
    required this.allowPublicSignup,
    required this.maxAttachmentBytes,
    required this.maxTextBytes,
  });

  final bool allowPublicSignup;
  final int maxAttachmentBytes;
  final int maxTextBytes;
}

class UserProfileDto {
  const UserProfileDto({
    required this.id,
    required this.username,
    required this.displayName,
    this.email,
    this.avatarMediaId,
  });

  final String id;
  final String username;
  final String displayName;
  final String? email;
  final String? avatarMediaId;
}

class AuthSessionDto {
  const AuthSessionDto({
    required this.user,
    required this.deviceId,
  });

  final UserProfileDto user;
  final String deviceId;
}

class DeviceDto {
  const DeviceDto({
    required this.deviceId,
    required this.deviceName,
    required this.platform,
    required this.appVersion,
    required this.lastSeenAtMs,
    required this.isCurrent,
  });

  final String deviceId;
  final String deviceName;
  final ClientPlatform platform;
  final String appVersion;
  final int lastSeenAtMs;
  final bool isCurrent;
}

class BlockedUserDto {
  const BlockedUserDto({
    required this.userId,
    required this.username,
    required this.displayName,
    required this.blockedAtMs,
  });

  final String userId;
  final String username;
  final String displayName;
  final int blockedAtMs;
}

class InviteDto {
  const InviteDto({
    required this.code,
    required this.inviteType,
    required this.expiresAtMs,
    this.conversationId,
  });

  final String code;
  final InviteTypeDto inviteType;
  final String? conversationId;
  final int expiresAtMs;
}
