import 'package:chat_client/entities/session/auth_session_state.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_events.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Pre-loaded offline session hydrated during app bootstrap (`BLK-G3-02`).
final initialAuthSessionProvider = Provider<AuthSessionDto?>((ref) => null);

/// Global session store listening to `ForceLoggedOutEvent` from `core-sdk`.
final sessionProvider = NotifierProvider<SessionController, AuthSessionState>(
  SessionController.new,
);

/// Convenience selector for current authenticated session to minimize widget rebuilds.
final authSessionProvider = Provider<AuthSessionDto?>((ref) {
  return ref.watch(sessionProvider.select((state) => state.session));
});

class SessionController extends Notifier<AuthSessionState> {
  @override
  AuthSessionState build() {
    ref.listen<AsyncValue<CoreEvent>>(coreEventsProvider, (_, next) {
      if (next case AsyncData<CoreEvent>(value: final ForceLoggedOutEvent event)) {
        state = AuthSessionState(forceLogoutBannerKey: event.userHintKey);
      }
    });
    final initial = ref.read(initialAuthSessionProvider);
    return AuthSessionState(session: initial);
  }

  void setSession(AuthSessionDto session) {
    state = AuthSessionState(session: session);
  }

  void clearSession({String? forceLogoutBannerKey}) {
    state = AuthSessionState(forceLogoutBannerKey: forceLogoutBannerKey);
  }

  void clearForceLogoutBanner() {
    state = state.copyWith(clearForceLogoutBanner: true);
  }

  Future<void> logout() async {
    try {
      await ref.read(chatCoreSdkProvider).authLogout();
    } on Object {
      // Clear local session even if network logout fails.
    }
    if (!ref.mounted) return;
    state = const AuthSessionState();
  }
}
