import 'package:chat_client/shared/sdk/sdk_types.dart';

/// Immutable authentication state managed by [AuthController].
class AuthState {
  const AuthState({
    this.session,
    this.authConfig,
    this.isLoading = false,
    this.isConfigLoading = false,
    this.errorMessage,
    this.infoMessage,
    this.forceLogoutBannerKey,
  });

  final AuthSessionDto? session;
  final AuthConfigDto? authConfig;
  final bool isLoading;
  final bool isConfigLoading;
  final String? errorMessage;
  final String? infoMessage;
  final String? forceLogoutBannerKey;

  bool get isAuthenticated => session != null;

  AuthState copyWith({
    AuthSessionDto? session,
    bool clearSession = false,
    AuthConfigDto? authConfig,
    bool? isLoading,
    bool? isConfigLoading,
    String? errorMessage,
    bool clearError = false,
    String? infoMessage,
    bool clearInfo = false,
    String? forceLogoutBannerKey,
    bool clearForceLogoutBanner = false,
  }) {
    return AuthState(
      session: clearSession ? null : (session ?? this.session),
      authConfig: authConfig ?? this.authConfig,
      isLoading: isLoading ?? this.isLoading,
      isConfigLoading: isConfigLoading ?? this.isConfigLoading,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
      infoMessage: clearInfo ? null : (infoMessage ?? this.infoMessage),
      forceLogoutBannerKey:
          clearForceLogoutBanner ? null : (forceLogoutBannerKey ?? this.forceLogoutBannerKey),
    );
  }
}
