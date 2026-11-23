import 'dart:async';

import 'package:chat_client/shared/sdk/sdk_bridge_calls_mixin.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_chat_mixin.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_events.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto_auth.dart' as frb_auth;
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;

export 'package:chat_client/shared/sdk/sdk_bridge_events.dart'
    show CallSignalNotification, SfuEventNotification;

/// Production [ChatCoreSdk] & [ChatCallSdk] implementation backed by FRB v2 (`core-sdk`).
///
/// Accepts an optional [frb_gen.RustLibApi] so unit tests can inject a mock API directly without
/// loading the native dynamic library (or initialize via `RustLib.initMock(api: ...)`).
class FrbChatCoreSdk
    with FrbChatOperationsMixin, FrbCallOperationsMixin
    implements ChatCoreSdk, ChatCallSdk {
  FrbChatCoreSdk({
    frb_gen.RustLibApi? api,
    void Function(String? refreshToken)? onSecretStoreSaveRequested,
    void Function(CallSignalNotification event)? onCallSignalReceived,
    void Function(SfuEventNotification event)? onSfuEventReceived,
  })  : _injectedApi = api,
        _onSecretStoreSaveRequested = onSecretStoreSaveRequested,
        _onCallSignalReceived = onCallSignalReceived,
        _onSfuEventReceived = onSfuEventReceived;

  final frb_gen.RustLibApi? _injectedApi;
  final void Function(String? refreshToken)? _onSecretStoreSaveRequested;
  final void Function(CallSignalNotification event)? _onCallSignalReceived;
  final void Function(SfuEventNotification event)? _onSfuEventReceived;

  Stream<frb_events.CoreEventEnvelope>? _rawEventsBroadcast;
  Stream<CoreEvent>? _eventsBroadcast;

  @override
  frb_gen.RustLibApi get frbApi =>
      // Generated `RustLib.instance` is annotated `@internal` by FRB v2; exposed here for live FFI.
      // ignore: invalid_use_of_internal_member
      _injectedApi ?? frb_gen.RustLib.instance.api;

  @override
  Future<T> guardFrbCall<T>(Future<T> Function() action) async {
    try {
      return await action();
    } catch (error, stackTrace) {
      Error.throwWithStackTrace(mapFrbError(error), stackTrace);
    }
  }

  @override
  Stream<frb_events.CoreEventEnvelope> get rawFrbEvents {
    return _rawEventsBroadcast ??= frbApi.crateApiSystemSubscribeEvents().asBroadcastStream();
  }

  @override
  Stream<CoreEvent> get events {
    return _eventsBroadcast ??= rawFrbEvents
        .transform<CoreEvent>(
          StreamTransformer<frb_events.CoreEventEnvelope, CoreEvent>.fromHandlers(
            handleData: (envelope, sink) {
              final mapped = mapFrbEventEnvelope(
                envelope,
                onSecretStoreSaveRequested: _onSecretStoreSaveRequested,
                onCallSignalReceived: _onCallSignalReceived,
                onSfuEventReceived: _onSfuEventReceived,
              );
              if (mapped != null) {
                sink.add(mapped);
              }
            },
            handleError: (error, stackTrace, sink) {
              sink.addError(mapFrbError(error), stackTrace);
            },
          ),
        )
        .asBroadcastStream();
  }

  // 1. Lifecycle & Maintenance

  @override
  Future<void> initCoreSdk(CoreInitConfig config) {
    return guardFrbCall(() => frbApi.crateApiSystemInitCoreSdk(config: toFrbInitConfig(config)));
  }

  /// Gracefully flushes `SQLite` WAL and stops `core-sdk` background tasks.
  Future<void> shutdownCoreSdk() {
    return guardFrbCall(frbApi.crateApiSystemShutdownCoreSdk);
  }

  @override
  Future<void> setMobileSecretTokens(String? refreshToken) {
    return guardFrbCall(
      () => frbApi.crateApiSystemSetMobileSecretTokens(refreshToken: refreshToken),
    );
  }

  @override
  Future<void> onAppLifecycleChanged(AppLifecyclePhase state) {
    return guardFrbCall(
      () => frbApi.crateApiSystemOnAppLifecycleChanged(state: toFrbLifecyclePhase(state)),
    );
  }

  @override
  Future<void> onNetworkChanged(NetworkStatus status) {
    return guardFrbCall(
      () => frbApi.crateApiSystemOnNetworkChanged(status: toFrbNetworkStatus(status)),
    );
  }

  @override
  Future<MaintenanceReportDto> runIdleMaintenance() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiSystemRunIdleMaintenance();
      return fromFrbMaintenanceReport(raw);
    });
  }

  @override
  Future<String> exportDiagnosticLogs(String destPath) {
    return guardFrbCall(() => frbApi.crateApiSystemExportDiagnosticLogs(destPath: destPath));
  }

  // 2. Auth, Devices, Profile, Blocks & Invites

  @override
  Future<AuthConfigDto> getAuthConfig() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiAuthGetAuthConfig();
      return fromFrbAuthConfig(raw);
    });
  }

  @override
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

  @override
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

  @override
  Future<AuthSessionDto?> authRestoreSession() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiAuthAuthRestoreSession();
      return raw == null ? null : fromFrbAuthSession(raw);
    });
  }

  @override
  Future<void> authLogout() => guardFrbCall(frbApi.crateApiAuthAuthLogout);

  @override
  Future<void> authChangePassword({
    required String currentPassword,
    required String newPassword,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiAuthAuthChangePassword(currentPw: currentPassword, newPw: newPassword),
    );
  }

  @override
  Future<void> authForgotPassword(String email) {
    return guardFrbCall(() => frbApi.crateApiAuthAuthForgotPassword(email: email));
  }

  @override
  Future<void> authResetPassword({
    required String resetToken,
    required String newPassword,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiAuthAuthResetPassword(resetToken: resetToken, newPw: newPassword),
    );
  }

  @override
  Future<List<DeviceDto>> listDevices() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiAuthListDevices();
      return raw.map(fromFrbDevice).toList();
    });
  }

  @override
  Future<void> revokeDevice(String deviceId) {
    return guardFrbCall(() => frbApi.crateApiAuthRevokeDevice(deviceId: deviceId));
  }

  /// Registers or updates APNs / PushKit VoIP / FCM push notification tokens.
  @override
  Future<void> updatePushTokens({String? pushToken, String? voipPushToken}) {
    return guardFrbCall(
      () => frbApi.crateApiAuthUpdatePushTokens(
        pushToken: pushToken,
        voipPushToken: voipPushToken,
      ),
    );
  }

  @override
  Future<UserProfileDto> getMyProfile() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiContactsGetMyProfile();
      return fromFrbUserProfile(raw);
    });
  }

  @override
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

  @override
  Future<List<UserProfileDto>> searchUsers(String usernameQuery) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiContactsSearchUsers(usernameQuery: usernameQuery);
      return raw.map(fromFrbUserProfile).toList();
    });
  }

  @override
  Future<List<BlockedUserDto>> listBlockedUsers() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiContactsListBlockedUsers();
      return raw.map(fromFrbBlockedUser).toList();
    });
  }

  @override
  Future<void> blockUser(String userId) {
    return guardFrbCall(() => frbApi.crateApiContactsBlockUser(userId: userId));
  }

  @override
  Future<void> unblockUser(String userId) {
    return guardFrbCall(() => frbApi.crateApiContactsUnblockUser(userId: userId));
  }

  @override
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

  @override
  Future<ConversationSummaryDto> redeemInvite(String code) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiContactsRedeemInvite(code: code);
      return fromFrbConversationSummary(raw);
    });
  }
}

/// Factory signature used by `app/bootstrap.dart` to construct [FrbChatCoreSdk] without importing
/// generated `src/rust/**` bindings outside `shared/sdk/**`.
typedef BootstrapSdkFactory = FrbChatCoreSdk Function({
  void Function(String? refreshToken)? onSecretStoreSaveRequested,
  void Function(CallSignalNotification event)? onCallSignalReceived,
  void Function(SfuEventNotification event)? onSfuEventReceived,
});

/// Creates a [FrbChatCoreSdk] instance for app bootstrap or tests.
FrbChatCoreSdk createBootstrapSdk({
  frb_gen.RustLibApi? api,
  void Function(String? refreshToken)? onSecretStoreSaveRequested,
  void Function(CallSignalNotification event)? onCallSignalReceived,
  void Function(SfuEventNotification event)? onSfuEventReceived,
}) {
  return FrbChatCoreSdk(
    api: api,
    onSecretStoreSaveRequested: onSecretStoreSaveRequested,
    onCallSignalReceived: onCallSignalReceived,
    onSfuEventReceived: onSfuEventReceived,
  );
}

/// Wraps an optional [frb_gen.RustLibApi] into a [BootstrapSdkFactory] for FSD-compliant injection.
BootstrapSdkFactory createBootstrapSdkFactory({frb_gen.RustLibApi? api}) {
  return ({
    void Function(String? refreshToken)? onSecretStoreSaveRequested,
    void Function(CallSignalNotification event)? onCallSignalReceived,
    void Function(SfuEventNotification event)? onSfuEventReceived,
  }) {
    return createBootstrapSdk(
      api: api,
      onSecretStoreSaveRequested: onSecretStoreSaveRequested,
      onCallSignalReceived: onCallSignalReceived,
      onSfuEventReceived: onSfuEventReceived,
    );
  };
}

/// Initializes the native `flutter_rust_bridge` v2 dynamic library once at app startup.
Future<void> ensureFrbInitialized() => frb_gen.RustLib.init();

/// Riverpod provider exposing the FRB v2-backed [FrbChatCoreSdk] instance.
final frbChatCoreSdkProvider = Provider<FrbChatCoreSdk>((ref) => FrbChatCoreSdk());

/// Builds the root [ProviderScope] override wiring [chatCoreSdkProvider] and
/// [chatCallSdkProvider] to [FrbChatCoreSdk].
Override buildFrbChatCoreSdkOverride({
  frb_gen.RustLibApi? api,
  void Function(String? refreshToken)? onSecretStoreSaveRequested,
  void Function(CallSignalNotification event)? onCallSignalReceived,
  void Function(SfuEventNotification event)? onSfuEventReceived,
}) {
  return chatCoreSdkProvider.overrideWithValue(
    createBootstrapSdk(
      api: api,
      onSecretStoreSaveRequested: onSecretStoreSaveRequested,
      onCallSignalReceived: onCallSignalReceived,
      onSfuEventReceived: onSfuEventReceived,
    ),
  );
}
