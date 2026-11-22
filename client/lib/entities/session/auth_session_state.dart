import 'package:chat_client/shared/sdk/sdk_types.dart';

/// Shared authenticated session state consumed across layers without importing `features/auth`.
class AuthSessionState {
  const AuthSessionState({
    this.session,
    this.forceLogoutBannerKey,
  });

  final AuthSessionDto? session;
  final String? forceLogoutBannerKey;

  bool get isAuthenticated => session != null;

  AuthSessionState copyWith({
    AuthSessionDto? session,
    bool clearSession = false,
    String? forceLogoutBannerKey,
    bool clearForceLogoutBanner = false,
  }) {
    return AuthSessionState(
      session: clearSession ? null : (session ?? this.session),
      forceLogoutBannerKey:
          clearForceLogoutBanner ? null : (forceLogoutBannerKey ?? this.forceLogoutBannerKey),
    );
  }
}
