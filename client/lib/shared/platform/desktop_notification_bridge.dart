import 'dart:developer' as developer;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// MethodChannel bridge for native Desktop Notifications (`US-023`).
///
/// Enforces the foreground/active-room & DND suppression rule so notifications only fire when
/// DND is off and the target room is NOT currently active in the foreground.
class DesktopNotificationBridge {
  DesktopNotificationBridge({
    MethodChannel channel = const MethodChannel('chat.videocall/desktop_notify'),
  }) : _channel = channel;

  final MethodChannel _channel;

  /// Pure policy check determining whether a room notification should be displayed.
  bool shouldNotify({
    required String conversationId,
    required String? activeConversationId,
    required bool isAppForeground,
    required bool isDndEnabled,
  }) {
    if (isDndEnabled) {
      return false;
    }
    if (isAppForeground &&
        activeConversationId != null &&
        activeConversationId == conversationId) {
      return false;
    }
    return true;
  }

  /// Displays a desktop notification for an incoming message unless suppressed by active room/DND.
  Future<bool> notifyIncomingMessage({
    required String conversationId,
    required String title,
    required String body,
    required String? activeConversationId,
    required bool isAppForeground,
    required bool isDndEnabled,
  }) async {
    final allowed = shouldNotify(
      conversationId: conversationId,
      activeConversationId: activeConversationId,
      isAppForeground: isAppForeground,
      isDndEnabled: isDndEnabled,
    );
    if (!allowed) {
      return false;
    }
    await _invokeSafe('showMessageNotification', <String, Object?>{
      'conversationId': conversationId,
      'title': title,
      'body': body,
    });
    return true;
  }

  /// Displays a desktop incoming call toast/notification with Accept/Decline unless DND is active
  /// or the call's room is already open in the foreground.
  Future<bool> notifyIncomingCall({
    required String callId,
    required String conversationId,
    required String callerName,
    required bool hasVideo,
    required String? activeConversationId,
    required bool isAppForeground,
    required bool isDndEnabled,
  }) async {
    final allowed = shouldNotify(
      conversationId: conversationId,
      activeConversationId: activeConversationId,
      isAppForeground: isAppForeground,
      isDndEnabled: isDndEnabled,
    );
    if (!allowed) {
      return false;
    }
    await _invokeSafe('showIncomingCallNotification', <String, Object?>{
      'callId': callId,
      'conversationId': conversationId,
      'callerName': callerName,
      'hasVideo': hasVideo,
    });
    return true;
  }

  Future<void> dismissNotification(String notificationId) async {
    await _invokeSafe('dismissNotification', <String, Object?>{
      'notificationId': notificationId,
    });
  }

  Future<void> _invokeSafe(String method, Map<String, Object?> args) async {
    try {
      await _channel.invokeMethod<void>(method, args);
    } on MissingPluginException {
      return;
    } on PlatformException catch (error, stackTrace) {
      developer.log(
        'DesktopNotificationBridge.$method failed.',
        name: 'chat_client.desktop_notify_bridge',
        error: error,
        stackTrace: stackTrace,
      );
    } on FlutterError {
      return;
    }
  }
}

/// Riverpod provider exposing [DesktopNotificationBridge].
final desktopNotificationBridgeProvider = Provider<DesktopNotificationBridge>(
  (ref) => DesktopNotificationBridge(),
);
