import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_invite_candidates_provider.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/contacts/contacts_controller.dart';
import 'package:chat_client/features/settings/settings_controller.dart';
import 'package:chat_client/pages/auth/device_management_page.dart';
import 'package:chat_client/pages/auth/login_page.dart';
import 'package:chat_client/pages/auth/password_pages.dart';
import 'package:chat_client/pages/auth/register_page.dart';
import 'package:chat_client/pages/call/call_page.dart';
import 'package:chat_client/pages/call/group_call_page.dart';
import 'package:chat_client/pages/chat/adaptive_workspace_shell.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/pages/chat/conversation_list_page.dart';
import 'package:chat_client/pages/chat/fts_search_page.dart';
import 'package:chat_client/pages/chat/group_details_page.dart';
import 'package:chat_client/pages/contacts/contacts_page.dart';
import 'package:chat_client/pages/e2ee/safety_number_dialog.dart';
import 'package:chat_client/pages/settings/settings_page.dart';
import 'package:chat_client/pages/storage/lan_qr_transfer_page.dart';
import 'package:chat_client/pages/storage/storage_security_page.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

export 'package:chat_client/shared/routing/app_routes.dart';

class _RouterRefreshNotifier extends ChangeNotifier {
  void refresh() => notifyListeners();
}

final appRouterProvider = Provider<GoRouter>((ref) {
  final refreshNotifier = _RouterRefreshNotifier();
  ref.listen<AuthSessionDto?>(authSessionProvider, (_, __) {
    refreshNotifier.refresh();
  });
  ref.onDispose(refreshNotifier.dispose);

  return GoRouter(
    initialLocation: AppRoutes.home,
    refreshListenable: refreshNotifier,
    redirect: (context, state) {
      final session = ref.read(authSessionProvider);
      final location = state.matchedLocation;
      final isPublicAuthRoute = location == AppRoutes.login ||
          location == AppRoutes.register ||
          location == AppRoutes.forgotPassword ||
          location == AppRoutes.resetPassword;

      if (session == null && !isPublicAuthRoute) {
        return AppRoutes.login;
      }
      if (session != null && isPublicAuthRoute) {
        return AppRoutes.home;
      }
      return null;
    },
    routes: <RouteBase>[
      ShellRoute(
        builder: (context, state, child) => _LocalThemeShell(child: child),
        routes: <RouteBase>[
          GoRoute(
            path: AppRoutes.home,
            name: 'home',
            builder: (context, state) => LayoutBuilder(
              builder: (_, constraints) => _useAdaptiveShellWidth(constraints.maxWidth)
                  ? const AdaptiveWorkspaceShell()
                  : const ConversationListPage(),
            ),
          ),
          GoRoute(
            path: AppRoutes.login,
            name: 'login',
            builder: (context, state) => const LoginPage(),
          ),
          GoRoute(
            path: AppRoutes.register,
            name: 'register',
            builder: (context, state) => const RegisterPage(),
          ),
          GoRoute(
            path: AppRoutes.forgotPassword,
            name: 'forgotPassword',
            builder: (context, state) => const ForgotPasswordPage(),
          ),
          GoRoute(
            path: AppRoutes.resetPassword,
            name: 'resetPassword',
            builder: (context, state) => const ResetPasswordPage(),
          ),
          GoRoute(
            path: AppRoutes.chatRoom,
            name: 'chatRoom',
            builder: (context, state) {
              final convId = state.pathParameters['conversationId'] ?? '';
              final anchorRaw = state.uri.queryParameters['anchorRowId'];
              final anchorRowId = anchorRaw != null ? int.tryParse(anchorRaw) : null;
              final isGroup = state.uri.queryParameters['isGroup'] == 'true';
              return LayoutBuilder(
                builder: (_, constraints) {
                  if (_useAdaptiveShellWidth(constraints.maxWidth) && anchorRowId == null) {
                    return AdaptiveWorkspaceShell(
                      initialConversationId: convId,
                      initialIsGroup: isGroup,
                    );
                  }
                  return ChatRoomPage(
                    conversationId: convId,
                    anchorRowId: anchorRowId,
                    isGroup: isGroup,
                  );
                },
              );
            },
          ),
          GoRoute(
            path: AppRoutes.groupDetails,
            name: 'groupDetails',
            builder: (context, state) {
              final convId = state.pathParameters['conversationId'] ?? '';
              return GroupDetailsPage(conversationId: convId);
            },
          ),
          GoRoute(
            path: AppRoutes.conversationSecurity,
            name: 'conversationSecurity',
            builder: (context, state) {
              final convId = state.pathParameters['conversationId'] ?? '';
              final peerId = state.uri.queryParameters['peerUserId'];
              return SafetyNumberViewPage(conversationId: convId, initialPeerUserId: peerId);
            },
          ),
          GoRoute(
            path: AppRoutes.search,
            name: 'search',
            builder: (context, state) {
              final convId = state.uri.queryParameters['conversationId'];
              return FtsSearchPage(conversationId: convId);
            },
          ),
          GoRoute(
            path: AppRoutes.contacts,
            name: 'contacts',
            builder: (context, state) => const ContactsPage(),
          ),
          GoRoute(
            path: AppRoutes.settings,
            name: 'settings',
            builder: (context, state) => const SettingsPage(),
          ),
          GoRoute(
            path: AppRoutes.changePassword,
            name: 'changePassword',
            builder: (context, state) => const ChangePasswordPage(),
          ),
          GoRoute(
            path: AppRoutes.devices,
            name: 'devices',
            builder: (context, state) => const DeviceManagementPage(),
          ),
          GoRoute(
            path: AppRoutes.storageSecurity,
            name: 'storageSecurity',
            builder: (context, state) => const StorageSecurityPage(),
          ),
          GoRoute(
            path: AppRoutes.lanTransfer,
            name: 'lanTransfer',
            builder: (context, state) => const LanQrTransferPage(),
          ),
          GoRoute(
            path: AppRoutes.call,
            name: 'call',
            builder: (context, state) {
              final callId = state.pathParameters['callId'] ?? '';
              final forceGroup = state.uri.queryParameters['group'] == '1';
              return _AdaptiveCallRouteView(callId: callId, forceGroup: forceGroup);
            },
          ),
        ],
      ),
    ],
  );
});

bool _useAdaptiveShellWidth(double width) {
  if (width >= AppBreakpoints.expandedMinWidth) {
    return true;
  }
  return AppBreakpoints.isDesktopPlatform(defaultTargetPlatform) &&
      width >= AppBreakpoints.mediumMinWidth;
}

class _AdaptiveCallRouteView extends ConsumerWidget {
  const _AdaptiveCallRouteView({required this.callId, this.forceGroup = false});

  final String callId;
  final bool forceGroup;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final groupState = ref.watch(groupCallControllerProvider);
    final matchesGroup = groupState.roomId.isNotEmpty &&
        groupState.phase != GroupCallPhase.idle &&
        (groupState.roomId == callId ||
            groupState.callId == callId ||
            groupState.conversationId == callId);
    if (forceGroup || (groupState.roomId.isNotEmpty && groupState.isLiveSession) || matchesGroup) {
      final convId = groupState.conversationId.isNotEmpty ? groupState.conversationId : callId;
      final localUserId = ref.watch(authSessionProvider)?.user.id ?? '';
      final candidates = mergeInviteCandidates(
        baseCandidates:
            ref.watch(callInviteCandidatesProvider).asData?.value ?? const <InviteCandidateItem>[],
        searchedContacts: ref.watch(userSearchProvider).results,
        excludedUserIds: <String>{
          if (localUserId.isNotEmpty) localUserId,
          for (final p in groupState.participants) p.userId,
        },
      );
      return GroupCallPage(
        conversationId: convId,
        roomTitle: groupState.roomTitle,
        inviteCandidates: candidates,
      );
    }
    return CallPage(callId: callId);
  }
}

class _LocalThemeShell extends ConsumerWidget {
  const _LocalThemeShell({required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final themeMode = ref.watch(themeModeProvider);
    if (themeMode == ThemeMode.system) {
      return child;
    }
    return Theme(
      data: themeMode == ThemeMode.dark ? AppTheme.dark() : AppTheme.light(),
      child: child,
    );
  }
}
