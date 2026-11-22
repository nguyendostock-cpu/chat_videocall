import 'package:chat_client/core/sdk_interface.dart';
import 'package:chat_client/core/theme.dart';
import 'package:chat_client/features/auth/auth_controller.dart';
import 'package:chat_client/features/auth/device_management_screen.dart';
import 'package:chat_client/features/auth/login_screen.dart';
import 'package:chat_client/features/auth/password_screens.dart';
import 'package:chat_client/features/auth/register_screen.dart';
import 'package:chat_client/features/chat/chat_room_screen.dart';
import 'package:chat_client/features/chat/conversation_list_screen.dart';
import 'package:chat_client/features/chat/fts_search_screen.dart';
import 'package:chat_client/features/chat/group_details_screen.dart';
import 'package:chat_client/features/contacts/contacts_screen.dart';
import 'package:chat_client/features/settings/settings_controller.dart';
import 'package:chat_client/features/settings/settings_screen.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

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
            builder: (context, state) => const ConversationListScreen(),
          ),
          GoRoute(
            path: AppRoutes.login,
            name: 'login',
            builder: (context, state) => const LoginScreen(),
          ),
          GoRoute(
            path: AppRoutes.register,
            name: 'register',
            builder: (context, state) => const RegisterScreen(),
          ),
          GoRoute(
            path: AppRoutes.forgotPassword,
            name: 'forgotPassword',
            builder: (context, state) => const ForgotPasswordScreen(),
          ),
          GoRoute(
            path: AppRoutes.resetPassword,
            name: 'resetPassword',
            builder: (context, state) => const ResetPasswordScreen(),
          ),
          GoRoute(
            path: AppRoutes.chatRoom,
            name: 'chatRoom',
            builder: (context, state) {
              final convId = state.pathParameters['conversationId'] ?? '';
              final anchorRaw = state.uri.queryParameters['anchorRowId'];
              final anchorRowId = anchorRaw != null ? int.tryParse(anchorRaw) : null;
              return ChatRoomScreen(
                conversationId: convId,
                anchorRowId: anchorRowId,
              );
            },
          ),
          GoRoute(
            path: AppRoutes.groupDetails,
            name: 'groupDetails',
            builder: (context, state) {
              final convId = state.pathParameters['conversationId'] ?? '';
              return GroupDetailsScreen(conversationId: convId);
            },
          ),
          GoRoute(
            path: AppRoutes.search,
            name: 'search',
            builder: (context, state) {
              final convId = state.uri.queryParameters['conversationId'];
              return FtsSearchScreen(conversationId: convId);
            },
          ),
          GoRoute(
            path: AppRoutes.contacts,
            name: 'contacts',
            builder: (context, state) => const ContactsScreen(),
          ),
          GoRoute(
            path: AppRoutes.settings,
            name: 'settings',
            builder: (context, state) => const SettingsScreen(),
          ),
          GoRoute(
            path: AppRoutes.changePassword,
            name: 'changePassword',
            builder: (context, state) => const ChangePasswordScreen(),
          ),
          GoRoute(
            path: AppRoutes.devices,
            name: 'devices',
            builder: (context, state) => const DeviceManagementScreen(),
          ),
        ],
      ),
    ],
  );
});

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

abstract final class AppRoutes {
  static const String home = '/';
  static const String login = '/login';
  static const String register = '/register';
  static const String forgotPassword = '/forgot-password';
  static const String resetPassword = '/reset-password';
  static const String chatRoom = '/conversations/:conversationId';
  static const String groupDetails = '/conversations/:conversationId/details';
  static const String search = '/search';
  static const String contacts = '/contacts';
  static const String settings = '/settings';
  static const String changePassword = '/settings/change-password';
  static const String devices = '/settings/devices';
}
