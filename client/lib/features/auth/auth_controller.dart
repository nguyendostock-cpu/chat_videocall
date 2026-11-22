import 'package:chat_client/core/sdk_interface.dart';
import 'package:chat_client/features/auth/auth_state.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Global auto-disposing stream of [CoreEvent] pushed from `core-sdk`.
final coreEventsProvider = StreamProvider.autoDispose<CoreEvent>((ref) {
  return ref.watch(chatCoreSdkProvider).events;
});

/// Global connection status derived from [ConnectionStateChangedEvent].
final connectionStateProvider = NotifierProvider<ConnectionStateController, ConnectionStateDto>(
  ConnectionStateController.new,
);

class ConnectionStateController extends Notifier<ConnectionStateDto> {
  @override
  ConnectionStateDto build() {
    ref.listen<AsyncValue<CoreEvent>>(coreEventsProvider, (_, next) {
      if (next case AsyncData<CoreEvent>(value: final ConnectionStateChangedEvent event)) {
        state = event.state;
      }
    });
    return ConnectionStateDto.connecting;
  }
}

/// Manages authentication session, registration config, passwords, and force-logout handling.
final authControllerProvider = NotifierProvider<AuthController, AuthState>(
  AuthController.new,
);

/// Convenience selector for current authenticated session to minimize widget rebuilds.
final authSessionProvider = Provider<AuthSessionDto?>((ref) {
  return ref.watch(authControllerProvider.select((state) => state.session));
});

class AuthController extends Notifier<AuthState> {
  @override
  AuthState build() {
    ref.listen<AsyncValue<CoreEvent>>(coreEventsProvider, (_, next) {
      if (next case AsyncData<CoreEvent>(value: final ForceLoggedOutEvent event)) {
        state = state.copyWith(
          clearSession: true,
          clearError: true,
          clearInfo: true,
          forceLogoutBannerKey: event.userHintKey,
        );
      }
    });
    return const AuthState();
  }

  /// Fetches server auth capabilities (`allowPublicSignup`, size limits).
  Future<void> loadAuthConfig() async {
    state = state.copyWith(isConfigLoading: true, clearError: true);
    try {
      final config = await ref.read(chatCoreSdkProvider).getAuthConfig();
      if (!ref.mounted) return;
      state = state.copyWith(authConfig: config, isConfigLoading: false);
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        isConfigLoading: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
    }
  }

  Future<bool> login({
    required String identifier,
    required String password,
  }) async {
    state = state.copyWith(
      isLoading: true,
      clearError: true,
      clearInfo: true,
      clearForceLogoutBanner: true,
    );
    try {
      final session = await ref.read(chatCoreSdkProvider).authLogin(
            identifier: identifier.trim(),
            password: password,
          );
      if (!ref.mounted) return false;
      state = state.copyWith(session: session, isLoading: false);
      return true;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = state.copyWith(
        isLoading: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
      return false;
    }
  }

  Future<bool> register({
    required String username,
    required String email,
    required String password,
    required String displayName,
    String? inviteCode,
  }) async {
    state = state.copyWith(
      isLoading: true,
      clearError: true,
      clearInfo: true,
      clearForceLogoutBanner: true,
    );
    try {
      final trimmedInvite = inviteCode?.trim();
      final session = await ref.read(chatCoreSdkProvider).authRegister(
            username: username.trim(),
            email: email.trim(),
            password: password,
            displayName: displayName.trim(),
            inviteCode: (trimmedInvite != null && trimmedInvite.isNotEmpty) ? trimmedInvite : null,
          );
      if (!ref.mounted) return false;
      state = state.copyWith(session: session, isLoading: false);
      return true;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = state.copyWith(
        isLoading: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
      return false;
    }
  }

  Future<void> logout() async {
    state = state.copyWith(isLoading: true, clearError: true, clearInfo: true);
    try {
      await ref.read(chatCoreSdkProvider).authLogout();
    } on Object {
      // Clear local session even if network logout fails.
    }
    if (!ref.mounted) return;
    state = const AuthState();
  }

  Future<bool> forgotPassword(String email) async {
    state = state.copyWith(isLoading: true, clearError: true, clearInfo: true);
    try {
      await ref.read(chatCoreSdkProvider).authForgotPassword(email.trim());
      if (!ref.mounted) return false;
      state = state.copyWith(
        isLoading: false,
        infoMessage: 'Nếu email tồn tại, mã đặt lại mật khẩu đã được gửi.',
      );
      return true;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = state.copyWith(
        isLoading: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
      return false;
    }
  }

  Future<bool> resetPassword({
    required String resetToken,
    required String newPassword,
  }) async {
    state = state.copyWith(isLoading: true, clearError: true, clearInfo: true);
    try {
      await ref.read(chatCoreSdkProvider).authResetPassword(
            resetToken: resetToken.trim(),
            newPassword: newPassword,
          );
      if (!ref.mounted) return false;
      state = state.copyWith(
        isLoading: false,
        clearSession: true,
        infoMessage: 'Đặt lại mật khẩu thành công. Vui lòng đăng nhập lại.',
      );
      return true;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = state.copyWith(
        isLoading: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
      return false;
    }
  }

  Future<bool> changePassword({
    required String currentPassword,
    required String newPassword,
  }) async {
    state = state.copyWith(isLoading: true, clearError: true, clearInfo: true);
    try {
      await ref.read(chatCoreSdkProvider).authChangePassword(
            currentPassword: currentPassword,
            newPassword: newPassword,
          );
      if (!ref.mounted) return false;
      state = state.copyWith(
        isLoading: false,
        infoMessage: 'Đã đổi mật khẩu. Toàn bộ thiết bị khác đã bị đăng xuất.',
      );
      return true;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = state.copyWith(
        isLoading: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
      return false;
    }
  }

  /// Clears local session immediately after self-revoking the active device.
  void clearSessionAfterSelfRevoke() {
    state = state.copyWith(
      clearSession: true,
      clearError: true,
      forceLogoutBannerKey: 'error.auth.session_revoked',
    );
  }

  void clearMessages() {
    state = state.copyWith(clearError: true, clearInfo: true);
  }
}

/// Manages active devices for the signed-in account.
final deviceManagementProvider =
    AsyncNotifierProvider.autoDispose<DeviceManagementController, List<DeviceDto>>(
  DeviceManagementController.new,
);

class DeviceManagementController extends AsyncNotifier<List<DeviceDto>> {
  @override
  Future<List<DeviceDto>> build() {
    return ref.watch(chatCoreSdkProvider).listDevices();
  }

  Future<void> refresh() async {
    state = const AsyncValue.loading();
    state = await AsyncValue.guard(
      () => ref.read(chatCoreSdkProvider).listDevices(),
    );
  }

  Future<bool> revokeDevice(DeviceDto device) async {
    try {
      await ref.read(chatCoreSdkProvider).revokeDevice(device.deviceId);
      if (!ref.mounted) return false;
      if (device.isCurrent) {
        ref.read(authControllerProvider.notifier).clearSessionAfterSelfRevoke();
        return true;
      }
      final current = state.value ?? <DeviceDto>[];
      state = AsyncValue.data(
        current.where((item) => item.deviceId != device.deviceId).toList(),
      );
      return true;
    } on Object catch (error, stackTrace) {
      if (!ref.mounted) return false;
      state = AsyncValue.error(error, stackTrace);
      return false;
    }
  }
}
