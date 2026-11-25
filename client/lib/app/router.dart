import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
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
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/call/active_call_return_bar.dart';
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
        builder: (context, state, child) =>
            _LocalThemeShell(currentPath: state.uri.path, child: child),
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
  const _LocalThemeShell({required this.currentPath, required this.child});

  final String currentPath;
  final Widget child;

  String _resolvePeerTitle(WidgetRef ref, CallSessionView callState) {
    final trimmed = callState.peerDisplayName.trim();
    if (trimmed.isNotEmpty && trimmed != 'Người dùng' && !looksLikeRawUuid(trimmed)) {
      return trimmed;
    }
    if (callState.conversationId.isNotEmpty && ref.exists(conversationListProvider)) {
      final list = ref.watch(conversationListProvider).asData?.value;
      final match = list?.where((c) => c.id == callState.conversationId).firstOrNull;
      final title = match?.title.trim() ?? '';
      if (title.isNotEmpty && !looksLikeRawUuid(title)) return title;
    }
    return trimmed;
  }

  String? _resolveCallSubtitle(CallUiPhase phase) {
    return switch (phase) {
      CallUiPhase.incomingRinging => L10nKeys.resolve(L10nKeys.callPhaseIncoming),
      CallUiPhase.outgoingRinging => L10nKeys.resolve(L10nKeys.callPhaseOutgoing),
      CallUiPhase.connecting => L10nKeys.resolve(L10nKeys.callPhaseConnecting),
      CallUiPhase.reconnecting => L10nKeys.resolve(L10nKeys.callPhaseReconnecting),
      _ => null,
    };
  }

  void _pushReturnCall(WidgetRef ref, String targetPath) {
    final router = ref.read(appRouterProvider);
    final activePath = router.routerDelegate.currentConfiguration.uri.path;
    if (!activePath.startsWith('/calls/')) {
      unawaited(router.push(targetPath));
    }
  }

  Widget? _buildActiveCallBar(WidgetRef ref) {
    if (ref.watch(authSessionProvider) == null || currentPath.startsWith('/calls/')) {
      return null;
    }
    final groupState = ref.watch(groupCallControllerProvider);
    if (groupState.isLiveSession &&
        (groupState.roomId.isNotEmpty || groupState.conversationId.isNotEmpty)) {
      final targetId = groupState.roomId.isNotEmpty ? groupState.roomId : groupState.conversationId;
      final groupNotifier = ref.read(groupCallControllerProvider.notifier);
      final subtitle = groupState.phase == GroupCallPhase.reconnectingMedia
          ? L10nKeys.resolve(L10nKeys.callGroupSfuReconnecting)
          : '${groupState.participants.length}/$kMaxSfuParticipants';
      return ActiveCallReturnBar(
        peerOrRoomTitle: groupState.roomTitle,
        seedId: groupState.conversationId.isNotEmpty ? groupState.conversationId : targetId,
        isGroup: true,
        isIncomingRinging: false,
        mediaKind:
            groupState.localControls.cameraEnabled ? CallMediaKind.video : CallMediaKind.audio,
        connectedAtMs: groupState.connectedAtMs,
        micMuted: groupState.localControls.micMuted,
        subtitleText: subtitle,
        onTapBar: () => _pushReturnCall(ref, AppRoutes.callPath(targetId, isGroup: true)),
        onToggleMic: () => unawaited(groupNotifier.toggleMic()),
        onEndCall: () => unawaited(groupNotifier.leaveCall()),
      );
    }

    final callState = ref.watch(callControllerProvider);
    if (!callState.isActiveSession || callState.callId.isEmpty) {
      return null;
    }
    final callNotifier = ref.read(callControllerProvider.notifier);
    final isConnected =
        callState.phase == CallUiPhase.active || callState.phase == CallUiPhase.reconnecting;
    return ActiveCallReturnBar(
      peerOrRoomTitle: _resolvePeerTitle(ref, callState),
      seedId: callState.peerUserId.isNotEmpty ? callState.peerUserId : callState.conversationId,
      isGroup: false,
      isIncomingRinging: callState.phase == CallUiPhase.incomingRinging,
      mediaKind: callState.mediaKind,
      connectedAtMs: isConnected ? callState.connectedAtMs : null,
      micMuted: callState.controls.micMuted,
      subtitleText: _resolveCallSubtitle(callState.phase),
      onTapBar: () => _pushReturnCall(ref, AppRoutes.callPath(callState.callId)),
      onToggleMic: () => unawaited(callNotifier.toggleMic()),
      onEndCall: () => unawaited(callNotifier.hangup()),
      onAcceptAudio: () => unawaited(callNotifier.acceptIncomingCall(withVideo: false)),
      onAcceptVideo: () => unawaited(callNotifier.acceptIncomingCall(withVideo: true)),
      onDecline: () => unawaited(callNotifier.declineIncomingCall()),
    );
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final themeMode = ref.watch(themeModeProvider);
    final activeCallBar = _buildActiveCallBar(ref);
    final content = activeCallBar == null
        ? child
        : Column(
            children: <Widget>[
              activeCallBar,
              Expanded(
                child: MediaQuery.removePadding(context: context, removeTop: true, child: child),
              ),
            ],
          );
    if (themeMode == ThemeMode.system) {
      return content;
    }
    return Theme(
      data: themeMode == ThemeMode.dark ? AppTheme.dark() : AppTheme.light(),
      child: content,
    );
  }
}
