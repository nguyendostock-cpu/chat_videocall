import 'dart:async';

import 'package:chat_client/app/router.dart';
import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/active_sfu_rooms_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/settings/settings_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/call/active_call_return_bar.dart';
import 'package:chat_client/widgets/call/active_sfu_room_banner.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Root `ShellRoute` theme wrapper hosting the persistent [ActiveCallReturnBar] and the
/// voluntary [ActiveSfuRoomBanner] (`HRK-W5-01`).
class AppThemeShell extends ConsumerWidget {
  const AppThemeShell({
    required this.currentPath,
    required this.child,
    super.key,
  });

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

  Future<void> _rejoinSfuRoom(
    BuildContext context,
    WidgetRef ref,
    ActiveSfuRoomPrompt room,
  ) async {
    final sfuRoomsNotifier = ref.read(activeSfuRoomsProvider.notifier);
    final groupNotifier = ref.read(groupCallControllerProvider.notifier);
    final router = ref.read(appRouterProvider);
    sfuRoomsNotifier.setJoining(room.roomId, true);
    try {
      final joined = await groupNotifier.joinOrStartGroupCall(
        conversationId: room.conversationId,
        roomTitle: room.roomTitle,
      );
      if (!context.mounted) return;
      if (joined) {
        sfuRoomsNotifier.removeRoom(room.roomId);
        final activeRoomId = ref.read(groupCallControllerProvider).roomId;
        final targetId = activeRoomId.isNotEmpty ? activeRoomId : room.roomId;
        final activePath = router.routerDelegate.currentConfiguration.uri.path;
        if (!activePath.startsWith('/calls/')) {
          unawaited(router.push(AppRoutes.callPath(targetId, isGroup: true)));
        }
      } else {
        sfuRoomsNotifier.setJoining(room.roomId, false);
      }
    } on Object {
      if (context.mounted) {
        sfuRoomsNotifier.setJoining(room.roomId, false);
      }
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

  Widget? _buildSfuRejoinBanner(BuildContext context, WidgetRef ref) {
    if (ref.watch(authSessionProvider) == null || currentPath.startsWith('/calls/')) {
      return null;
    }
    final rooms = ref.watch(activeSfuRoomsProvider);
    if (rooms.isEmpty) {
      return null;
    }
    final room = rooms.first;
    return ActiveSfuRoomBanner(
      room: room,
      onRejoin: () => unawaited(_rejoinSfuRoom(context, ref, room)),
      onDismiss: () => ref.read(activeSfuRoomsProvider.notifier).dismiss(room.roomId),
    );
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final themeMode = ref.watch(themeModeProvider);
    final topBanner = _buildActiveCallBar(ref) ?? _buildSfuRejoinBanner(context, ref);
    final content = topBanner == null
        ? child
        : Column(
            children: <Widget>[
              topBanner,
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
