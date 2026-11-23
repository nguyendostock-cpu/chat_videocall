import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_events.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';

export 'package:chat_client/shared/sdk/core_events_provider.dart';
export 'package:chat_client/shared/sdk/sdk_call_interface.dart';
export 'package:chat_client/shared/sdk/sdk_chat_types.dart';
export 'package:chat_client/shared/sdk/sdk_errors.dart';
export 'package:chat_client/shared/sdk/sdk_events.dart';
export 'package:chat_client/shared/sdk/sdk_types.dart';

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
  Future<AuthSessionDto?> authRestoreSession();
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
  Future<void> updatePushTokens({String? pushToken, String? voipPushToken});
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
