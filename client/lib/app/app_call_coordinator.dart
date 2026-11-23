import 'dart:async';

import 'package:chat_client/app/router.dart';
import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/pending_chat_navigation_provider.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Keeps [callControllerProvider] mounted throughout an authenticated session and coordinates
/// root-level GoRouter navigation for incoming calls and desktop notification clicks
/// (`BLK-G3-P2-02`).
class AppCallCoordinator extends ConsumerWidget {
  const AppCallCoordinator({
    required this.child,
    super.key,
  });

  final Widget child;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final session = ref.watch(authSessionProvider);
    if (session != null) {
      ref.listen<CallSessionView>(callControllerProvider, (prev, next) {
        _handleCallTransition(ref: ref, prev: prev, next: next);
      });
      ref.listen<PendingChatNavigationRequest?>(pendingChatNavigationProvider, (_, next) {
        _handleChatNotificationNavigation(ref: ref, request: next);
      });
    }
    return child;
  }

  void _handleCallTransition({
    required WidgetRef ref,
    required CallSessionView? prev,
    required CallSessionView next,
  }) {
    if (next.callId.isEmpty || !_isAutoNavigationPhase(next.phase)) {
      return;
    }
    final transitionedToLive =
        prev == null || prev.callId != next.callId || !_isAutoNavigationPhase(prev.phase);
    if (!transitionedToLive) {
      return;
    }
    final targetPath = AppRoutes.callPath(next.callId);
    final router = ref.read(appRouterProvider);
    final currentPath = router.routerDelegate.currentConfiguration.uri.path;
    if (currentPath != targetPath) {
      unawaited(router.push(targetPath));
    }
  }

  void _handleChatNotificationNavigation({
    required WidgetRef ref,
    required PendingChatNavigationRequest? request,
  }) {
    if (request == null) {
      return;
    }
    ref.read(pendingChatNavigationProvider.notifier).clear();
    final targetPath = AppRoutes.chatRoomPath(request.conversationId);
    final router = ref.read(appRouterProvider);
    final currentPath = router.routerDelegate.currentConfiguration.uri.path;
    if (currentPath != targetPath) {
      router.go(targetPath);
    }
  }

  bool _isAutoNavigationPhase(CallUiPhase phase) {
    return phase == CallUiPhase.incomingRinging ||
        phase == CallUiPhase.connecting ||
        phase == CallUiPhase.active;
  }
}
