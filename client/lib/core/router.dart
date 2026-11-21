import 'package:chat_client/core/l10n_keys.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

final appRouterProvider = Provider<GoRouter>((ref) {
  return GoRouter(
    initialLocation: AppRoutes.home,
    routes: <RouteBase>[
      GoRoute(
        path: AppRoutes.home,
        name: 'home',
        builder: (context, state) => const _BootstrapHomeScreen(),
      ),
    ],
  );
});

abstract final class AppRoutes {
  static const String home = '/';
  static const String login = '/login';
  static const String register = '/register';
  static const String chatRoom = '/conversations/:conversationId';
  static const String settings = '/settings';
}

class _BootstrapHomeScreen extends StatelessWidget {
  const _BootstrapHomeScreen();

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: Text(L10nKeys.resolve(L10nKeys.appTitle)),
      ),
      body: Center(
        child: Text(L10nKeys.resolve(L10nKeys.bootstrapReady)),
      ),
    );
  }
}
