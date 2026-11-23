import 'package:chat_client/shared/sdk/sdk_bridge_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto_auth.dart' as frb_auth;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;

/// Authentication, device management, profile, block-list, and invite methods for [FrbChatCoreSdk].
mixin FrbAuthAndContactsMixin {
  frb_gen.RustLibApi get frbApi;

  Future<T> guardFrbCall<T>(Future<T> Function() action);

  Future<AuthConfigDto> getAuthConfig() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiAuthGetAuthConfig();
      return fromFrbAuthConfig(raw);
    });
  }

  Future<AuthSessionDto> authRegister({
    required String username,
    required String email,
    required String password,
    required String displayName,
    String? inviteCode,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiAuthAuthRegister(
        req: frb_auth.RegisterInput(
          username: username,
          email: email,
          password: password,
          displayName: displayName,
          inviteCode: inviteCode,
        ),
      );
      return fromFrbAuthSession(raw);
    });
  }

  Future<AuthSessionDto> authLogin({
    required String identifier,
    required String password,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiAuthAuthLogin(
        req: frb_auth.LoginInput(identifier: identifier, password: password),
      );
      return fromFrbAuthSession(raw);
    });
  }

  Future<AuthSessionDto?> authRestoreSession() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiAuthAuthRestoreSession();
      return raw == null ? null : fromFrbAuthSession(raw);
    });
  }

  Future<void> authLogout() => guardFrbCall(frbApi.crateApiAuthAuthLogout);

  Future<void> authChangePassword({
    required String currentPassword,
    required String newPassword,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiAuthAuthChangePassword(currentPw: currentPassword, newPw: newPassword),
    );
  }

  Future<void> authForgotPassword(String email) {
    return guardFrbCall(() => frbApi.crateApiAuthAuthForgotPassword(email: email));
  }

  Future<void> authResetPassword({
    required String resetToken,
    required String newPassword,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiAuthAuthResetPassword(resetToken: resetToken, newPw: newPassword),
    );
  }

  Future<List<DeviceDto>> listDevices() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiAuthListDevices();
      return raw.map(fromFrbDevice).toList();
    });
  }

  Future<void> revokeDevice(String deviceId) {
    return guardFrbCall(() => frbApi.crateApiAuthRevokeDevice(deviceId: deviceId));
  }

  /// Registers or updates APNs / PushKit VoIP / FCM push notification tokens.
  Future<void> updatePushTokens({String? pushToken, String? voipPushToken}) {
    return guardFrbCall(
      () => frbApi.crateApiAuthUpdatePushTokens(
        pushToken: pushToken,
        voipPushToken: voipPushToken,
      ),
    );
  }

  Future<UserProfileDto> getMyProfile() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiContactsGetMyProfile();
      return fromFrbUserProfile(raw);
    });
  }

  Future<UserProfileDto> updateMyProfile({
    String? displayName,
    String? avatarFilePath,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiContactsUpdateMyProfile(
        displayName: displayName,
        avatarFilePath: avatarFilePath,
      );
      return fromFrbUserProfile(raw);
    });
  }

  Future<List<UserProfileDto>> searchUsers(String usernameQuery) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiContactsSearchUsers(usernameQuery: usernameQuery);
      return raw.map(fromFrbUserProfile).toList();
    });
  }

  Future<List<BlockedUserDto>> listBlockedUsers() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiContactsListBlockedUsers();
      return raw.map(fromFrbBlockedUser).toList();
    });
  }

  Future<void> blockUser(String userId) {
    return guardFrbCall(() => frbApi.crateApiContactsBlockUser(userId: userId));
  }

  Future<void> unblockUser(String userId) {
    return guardFrbCall(() => frbApi.crateApiContactsUnblockUser(userId: userId));
  }

  Future<InviteDto> createInvite({
    required InviteTypeDto inviteType,
    required int expiresInHours,
    String? conversationId,
    int? maxUses,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiContactsCreateInvite(
        req: frb_auth.CreateInviteInput(
          inviteType: toFrbInviteType(inviteType),
          conversationId: conversationId,
          maxUses: maxUses,
          expiresInHours: expiresInHours,
        ),
      );
      return fromFrbInvite(raw);
    });
  }

  Future<ConversationSummaryDto> redeemInvite(String code) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiContactsRedeemInvite(code: code);
      return fromFrbConversationSummary(raw);
    });
  }
}
