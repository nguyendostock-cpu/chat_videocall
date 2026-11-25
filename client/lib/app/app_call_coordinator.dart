import 'dart:async';

import 'package:chat_client/app/router.dart';
import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/active_sfu_rooms_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/call/pending_call_navigation_provider.dart';
import 'package:chat_client/features/call/pending_chat_navigation_provider.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Keeps [callControllerProvider] and [groupCallControllerProvider] mounted throughout an
/// authenticated session and coordinates root-level GoRouter navigation (`BLK-G3-P2-02`, `WP-28b`).
class AppCallCoordinator extends ConsumerWidget {
  const AppCallCoordinator({required this.child, super.key});

  final Widget child;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    ref.watch(connectionStateProvider);
    final session = ref.watch(authSessionProvider);
    if (session != null) {
      ref.watch(activeSfuRoomsProvider);
      ref.listen<CallSessionView>(callControllerProvider, (prev, next) {
        _handleCallTransition(ref: ref, prev: prev, next: next);
      });
      ref.listen<GroupCallSessionState>(groupCallControllerProvider, (prev, next) {
        _handleGroupCallTransition(ref: ref, prev: prev, next: next);
      });
      ref.listen<PendingChatNavigationRequest?>(pendingChatNavigationProvider, (_, next) {
        _handleChatNotificationNavigation(ref: ref, request: next);
      });
      ref.listen<PendingCallNavigationRequest?>(pendingCallNavigationProvider, (_, next) {
        _handleActiveCallNotificationNavigation(ref: ref, request: next);
      });
    }
    return child;
  }

  void _handleGroupCallTransition({
    required WidgetRef ref,
    required GroupCallSessionState? prev,
    required GroupCallSessionState next,
  }) {
    final router = ref.read(appRouterProvider);
    final currentPath = router.routerDelegate.currentConfiguration.uri.path;
    if (next.phase == GroupCallPhase.kicked && prev?.phase != GroupCallPhase.kicked) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        final path = router.routerDelegate.currentConfiguration.uri.path;
        if (path.startsWith('/calls/')) {
          if (router.canPop()) {
            router.pop();
          } else {
            router.go(AppRoutes.home);
          }
        }
      });
      return;
    }
    final activeId = next.roomId;
    if (activeId.isEmpty || !next.isLiveSession) {
      return;
    }
    final transitionedToLive = prev == null || !prev.isLiveSession || prev.roomId.isEmpty;
    if (!transitionedToLive || currentPath.startsWith('/calls/')) {
      return;
    }
    unawaited(router.push(AppRoutes.callPath(activeId, isGroup: true)));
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

  void _handleActiveCallNotificationNavigation({
    required WidgetRef ref,
    required PendingCallNavigationRequest? request,
  }) {
    if (request == null) {
      return;
    }
    ref.read(pendingCallNavigationProvider.notifier).clear();
    final targetPath = AppRoutes.callPath(request.callId, isGroup: request.isGroup);
    final router = ref.read(appRouterProvider);
    final currentUri = router.routerDelegate.currentConfiguration.uri.toString();
    if (currentUri != targetPath) {
      unawaited(router.push(targetPath));
    }
  }

  bool _isAutoNavigationPhase(CallUiPhase phase) {
    return phase == CallUiPhase.incomingRinging ||
        phase == CallUiPhase.outgoingRinging ||
        phase == CallUiPhase.connecting ||
        phase == CallUiPhase.active ||
        phase == CallUiPhase.reconnecting;
  }
}
