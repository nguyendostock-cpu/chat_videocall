import 'package:chat_client/core/l10n_keys.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Mirrors the 17 canonical error codes from `api-design.md` §5.
enum CoreErrorCode {
  invalidInput,
  unauthenticated,
  sessionRevoked,
  sessionCompromised,
  forbidden,
  notFound,
  conflict,
  rateLimited,
  payloadTooLarge,
  quotaExceeded,
  mediaExpired,
  syncGapExpired,
  timelineEpochReset,
  upgradeRequired,
  roomCapacityReached,
  serviceUnavailable,
  internal,
}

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

class CoreError implements Exception {
  const CoreError({
    required this.code,
    required this.isRetryable,
    required this.userHintKey,
    this.retryAfterMs,
  });

  final CoreErrorCode code;
  final bool isRetryable;
  final int? retryAfterMs;
  final String userHintKey;
}

/// Resolves any error thrown by `core-sdk` into a localized UI message via [L10nKeys].
String resolveCoreErrorMessage(Object error) {
  if (error is CoreError) {
    return L10nKeys.resolve(error.userHintKey);
  }
  return L10nKeys.resolve(L10nKeys.errorInternal);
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

/// Pure Dart Control Plane boundary backed by `core-sdk` FRB v2 (`api-design.md` §4.2).
abstract interface class ChatCoreSdk {
  Stream<CoreEvent> get events;

  // 1. Lifecycle & Maintenance
  Future<void> initCoreSdk(CoreInitConfig config);
  Future<void> setMobileSecretTokens(String? refreshToken);
  Future<void> onAppLifecycleChanged(AppLifecyclePhase state);
  Future<void> onNetworkChanged(NetworkStatus status);
  Future<MaintenanceReportDto> runIdleMaintenance();
  Future<String> exportDiagnosticLogs(String destPath);

  // 2. Auth, Devices, Profile, Blocks & Invites (includes all HRK-G2-03 functions)
  Future<AuthConfigDto> getAuthConfig();
  Future<AuthSessionDto> authRegister({
    required String username,
    required String email,
    required String password,
    required String displayName,
    String? inviteCode,
  });
  Future<AuthSessionDto> authLogin({
    required String identifier,
    required String password,
  });
  Future<void> authLogout();
  Future<void> authChangePassword({
    required String currentPassword,
    required String newPassword,
  });
  Future<void> authForgotPassword(String email);
  Future<void> authResetPassword({
    required String resetToken,
    required String newPassword,
  });
  Future<List<DeviceDto>> listDevices();
  Future<void> revokeDevice(String deviceId);
  Future<UserProfileDto> getMyProfile();
  Future<UserProfileDto> updateMyProfile({
    String? displayName,
    String? avatarFilePath,
  });
  Future<List<UserProfileDto>> searchUsers(String usernameQuery);
  Future<List<BlockedUserDto>> listBlockedUsers();
  Future<void> blockUser(String userId);
  Future<void> unblockUser(String userId);
  Future<InviteDto> createInvite({
    required InviteTypeDto inviteType,
    required int expiresInHours,
    String? conversationId,
    int? maxUses,
  });
  Future<ConversationSummaryDto> redeemInvite(String code);

  // 3. Conversations, Messaging, Outbox & FTS5 Vietnamese Search
  Future<List<ConversationSummaryDto>> listConversations({
    required int limit,
    int? beforeMs,
  });
  Future<ConversationSummaryDto> createConversation({
    required bool isGroup,
    required List<String> memberUserIds,
    String? title,
  });
  Future<ConversationDetailDto> getConversationDetails(String conversationId);
  Future<ConversationSummaryDto> updateConversation({
    required String conversationId,
    String? title,
    String? avatarFilePath,
  });
  Future<ConversationDetailDto> addConversationMembers({
    required String conversationId,
    required List<String> userIds,
  });
  Future<void> updateMemberRole({
    required String conversationId,
    required String userId,
    required MemberRoleDto role,
  });
  Future<void> removeMember({
    required String conversationId,
    required String userId,
    String? successorId,
  });
  Future<List<MessageDto>> getMessagesPage({
    required String conversationId,
    required PageDirection direction,
    required int limit,
    int? anchorRowId,
  });
  Future<MessageDto> sendTextMessage({
    required String conversationId,
    required String bodyText,
    String? replyToMsgId,
  });
  Future<void> retryOutboxMessage(String clientMsgId);
  Future<void> editMessage({
    required String conversationId,
    required String serverMsgId,
    required String newBody,
  });
  Future<void> revokeMessage({
    required String conversationId,
    required String serverMsgId,
  });
  Future<void> markConversationRead({
    required String conversationId,
    required int seqId,
  });
  Future<List<FtsSearchHitDto>> searchMessagesFts({
    required String query,
    required int limit,
    required int offset,
    String? conversationId,
  });

  // 4. Media File-Path Streaming (Zero 25MB FFI Buffer Copy)
  Future<MessageDto> sendMediaFile({
    required String conversationId,
    required String localFilePath,
    String? caption,
  });
  Future<String> downloadMediaFile(String mediaId);
  Future<int> evictMediaCacheLru(int targetFreeBytes);
}

final chatCoreSdkProvider = Provider<ChatCoreSdk>((ref) {
  throw UnimplementedError('ChatCoreSdk provider must be overridden at app startup (WP-10).');
});
