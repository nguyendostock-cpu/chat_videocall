import 'dart:developer' as developer;

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';

/// Callback signature invoked when an OS incoming call push wakes Flutter.
typedef IncomingPushCallback = Future<void> Function({
  required String callId,
  required String conversationId,
  required String callerUserId,
  required String callerDisplayName,
  required CallMediaKind mediaKind,
  required int createdAtMs,
  bool notifyCallKitIncoming,
  bool notifyAndroidIncoming,
});

/// Routes OS-originated events from iOS CallKit/PushKit, Android Telecom/Notifications, and
/// Desktop Notification EventChannels into [CallController] actions (`BUG-P2-003`, `BUG-P2-004`).
class CallOsEventRouter {
  const CallOsEventRouter({
    required this.readState,
    required this.callSdk,
    required this.onAcceptIncoming,
    required this.onDeclineIncoming,
    required this.onHangup,
    required this.onToggleMic,
    required this.onSetAudioRoute,
    required this.onIncomingPush,
    required this.onActivateConversation,
    this.onOpenActiveCall,
  });

  final CallSessionView Function() readState;
  final ChatCallSdk callSdk;
  final Future<void> Function({required bool withVideo}) onAcceptIncoming;
  final Future<void> Function({String reason}) onDeclineIncoming;
  final Future<void> Function({String reason}) onHangup;
  final Future<void> Function() onToggleMic;
  final Future<void> Function(CallAudioRoute route) onSetAudioRoute;
  final IncomingPushCallback onIncomingPush;
  final void Function(String conversationId) onActivateConversation;
  final void Function({required String callId, required bool isGroup})? onOpenActiveCall;

  Future<void> handleCallKitAction(CallKitActionEvent action) async {
    if (action.kind == CallKitActionKind.voipTokenUpdated) {
      await _syncVoipToken(action.voipToken);
      return;
    }
    final current = readState();
    if (action.kind == CallKitActionKind.incomingPush) {
      if (action.callId.isEmpty || (current.callId == action.callId && current.isActiveSession)) {
        return;
      }
      await onIncomingPush(
        callId: action.callId,
        conversationId: action.conversationId ?? '',
        callerUserId: _resolveCallerUserId(action.callerUserId),
        callerDisplayName: _resolveCallerName(action.callerName),
        mediaKind: (action.hasVideo ?? false) ? CallMediaKind.video : CallMediaKind.audio,
        createdAtMs: action.createdAtMs ?? DateTime.now().millisecondsSinceEpoch,
        notifyCallKitIncoming: false,
      );
      return;
    }
    if (action.callId != current.callId || !current.isActiveSession) {
      return;
    }
    switch (action.kind) {
      case CallKitActionKind.answer:
        await onAcceptIncoming(withVideo: current.mediaKind == CallMediaKind.video);
      case CallKitActionKind.decline:
        await onDeclineIncoming(reason: action.reason ?? 'DECLINED');
      case CallKitActionKind.end:
        await onHangup(reason: action.reason ?? 'NORMAL');
      case CallKitActionKind.muteToggled:
        if (action.muted != null && action.muted != current.controls.micMuted) {
          await onToggleMic();
        }
      case CallKitActionKind.audioRouteChanged:
        final route = _resolveAudioRoute(action.audioRoute);
        if (route != null) {
          await onSetAudioRoute(route);
        }
      case CallKitActionKind.incomingPush:
      case CallKitActionKind.voipTokenUpdated:
        break;
    }
  }

  Future<void> handleAndroidCallEvent(AndroidCallEvent event) async {
    if (event.kind == AndroidCallEventKind.activeCallOpened) {
      if (event.callId.isNotEmpty) {
        onOpenActiveCall?.call(callId: event.callId, isGroup: event.isGroup ?? false);
      }
      return;
    }
    final current = readState();
    if (event.kind == AndroidCallEventKind.incomingPush ||
        event.kind == AndroidCallEventKind.incomingUiOpened) {
      if (event.callId.isEmpty || (current.callId == event.callId && current.isActiveSession)) {
        return;
      }
      await onIncomingPush(
        callId: event.callId,
        conversationId: event.conversationId ?? '',
        callerUserId: _resolveCallerUserId(event.callerUserId),
        callerDisplayName: _resolveCallerName(event.callerName),
        mediaKind: (event.hasVideo ?? false) ? CallMediaKind.video : CallMediaKind.audio,
        createdAtMs: event.createdAtMs ?? DateTime.now().millisecondsSinceEpoch,
        notifyAndroidIncoming: false,
      );
      return;
    }
    if (event.callId != current.callId || !current.isActiveSession) {
      return;
    }
    switch (event.kind) {
      case AndroidCallEventKind.callAccepted:
        await onAcceptIncoming(withVideo: current.mediaKind == CallMediaKind.video);
      case AndroidCallEventKind.callDeclined:
        await onDeclineIncoming(reason: event.reason ?? 'DECLINED');
      case AndroidCallEventKind.callEnded:
      case AndroidCallEventKind.telecomDisconnected:
        final reason = event.reason ?? 'NORMAL';
        if (current.phase == CallUiPhase.incomingRinging && reason.toLowerCase() == 'declined') {
          await onDeclineIncoming();
        } else {
          await onHangup(reason: reason);
        }
      case AndroidCallEventKind.telecomAudioState:
        if (event.muted != null && event.muted != current.controls.micMuted) {
          await onToggleMic();
        }
        final route = _resolveAudioRoute(event.audioRoute);
        if (route != null && route != current.controls.audioRoute) {
          await onSetAudioRoute(route);
        }
      case AndroidCallEventKind.incomingPush:
      case AndroidCallEventKind.incomingUiOpened:
      case AndroidCallEventKind.activeCallOpened:
        break;
    }
  }

  Future<void> handleDesktopNotificationEvent(DesktopNotificationEvent event) async {
    final current = readState();
    switch (event.kind) {
      case DesktopNotificationEventKind.callAccepted:
        if (event.callId != null && event.callId == current.callId && current.isActiveSession) {
          await onAcceptIncoming(withVideo: current.mediaKind == CallMediaKind.video);
        }
      case DesktopNotificationEventKind.callDeclined:
        if (event.callId != null && event.callId == current.callId && current.isActiveSession) {
          await onDeclineIncoming();
        }
      case DesktopNotificationEventKind.notificationClicked:
        final conversationId = event.conversationId;
        if (conversationId != null && conversationId.isNotEmpty) {
          onActivateConversation(conversationId);
        }
      case DesktopNotificationEventKind.notificationClosed:
        break;
    }
  }

  Future<void> _syncVoipToken(String? token) async {
    if (token == null || token.isEmpty) {
      return;
    }
    try {
      await callSdk.updatePushTokens(voipPushToken: token);
    } on Object catch (error, stackTrace) {
      developer.log(
        'CallOsEventRouter failed to sync VoIP push token.',
        name: 'chat_client.call_os_event_router',
        error: error,
        stackTrace: stackTrace,
      );
    }
  }

  String _resolveCallerUserId(String? rawUserId) {
    return rawUserId != null && rawUserId.isNotEmpty ? rawUserId : 'peer';
  }

  String _resolveCallerName(String? rawName) {
    return rawName != null && rawName.isNotEmpty ? rawName : 'Người dùng';
  }

  CallAudioRoute? _resolveAudioRoute(String? rawRoute) {
    if (rawRoute == null || rawRoute.isEmpty) {
      return null;
    }
    final normalized = rawRoute.toLowerCase();
    for (final candidate in CallAudioRoute.values) {
      if (candidate.name == normalized) {
        return candidate;
      }
    }
    return null;
  }
}
