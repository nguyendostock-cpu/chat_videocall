import 'package:chat_client/app/app_call_coordinator.dart';
import 'package:chat_client/app/app_lifecycle_observer.dart';
import 'package:chat_client/app/router.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Root Material 3 router-configured application widget.
class ChatClientApp extends ConsumerWidget {
  const ChatClientApp({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final router = ref.watch(appRouterProvider);
    return AppLifecycleObserver(
      child: AppCallCoordinator(
        child: MaterialApp.router(
          title: 'Chat & Video Call',
          debugShowCheckedModeBanner: false,
          theme: AppTheme.light(),
          darkTheme: AppTheme.dark(),
          routerConfig: router,
        ),
      ),
    );
  }
}
