import 'dart:async';
import 'dart:developer' as developer;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Event kinds emitted over `chat.videocall/desktop_notify_events` across Win/macOS/Linux (`US-023`).
enum DesktopNotificationEventKind {
  callAccepted,
  callDeclined,
  notificationClicked,
  notificationClosed,
}

/// Typed event forwarded when the user clicks or acts on a native Desktop notification.
class DesktopNotificationEvent {
  const DesktopNotificationEvent({
    required this.kind,
    this.callId,
    this.notificationId,
    this.conversationId,
    this.activationToken,
  });

  final DesktopNotificationEventKind kind;
  final String? callId;
  final String? notificationId;
  final String? conversationId;
  final String? activationToken;
}

/// MethodChannel & EventChannel bridge for native Desktop Notifications (`US-023`).
///
/// Enforces the foreground/active-room & DND suppression rule so notifications only fire when
/// DND is off and the target room is NOT currently active in the foreground.
class DesktopNotificationBridge {
  DesktopNotificationBridge({
    MethodChannel channel = const MethodChannel('chat.videocall/desktop_notify'),
    EventChannel eventChannel = const EventChannel('chat.videocall/desktop_notify_events'),
  })  : _channel = channel,
        _eventChannel = eventChannel;

  final MethodChannel _channel;
  final EventChannel _eventChannel;
  final StreamController<DesktopNotificationEvent> _eventController =
      StreamController<DesktopNotificationEvent>.broadcast();
  StreamSubscription<Object?>? _eventSubscription;
  bool _listenerRegistered = false;

  /// Stream of OS desktop notification actions (Accept/Decline/Clicked/Closed).
  Stream<DesktopNotificationEvent> get events {
    _ensureEventListener();
    return _eventController.stream;
  }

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
    if (isAppForeground && activeConversationId != null && activeConversationId == conversationId) {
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

  Future<void> activateWindow({String? activationToken}) async {
    await _invokeSafe('activateWindow', <String, Object?>{
      if (activationToken != null && activationToken.isNotEmpty) 'activationToken': activationToken,
    });
  }

  Future<void> dispose() async {
    _listenerRegistered = false;
    try {
      await _eventSubscription?.cancel();
    } on MissingPluginException {
      // Safe cleanup when native plugin is absent.
    } on PlatformException {
      // Safe cleanup on teardown.
    } on FlutterError {
      // Safe cleanup on teardown.
    }
    _eventSubscription = null;
    await _eventController.close();
  }

  void _ensureEventListener() {
    if (_listenerRegistered) {
      return;
    }
    _listenerRegistered = true;
    try {
      _eventSubscription = _eventChannel.receiveBroadcastStream().listen(
            _handleNativeEvent,
            onError: _handleEventError,
            cancelOnError: true,
          );
    } on MissingPluginException {
      _eventSubscription = null;
    } on PlatformException catch (error, stackTrace) {
      developer.log(
        'DesktopNotificationBridge event channel subscribe failed.',
        name: 'chat_client.desktop_notify_bridge',
        error: error,
        stackTrace: stackTrace,
      );
      _eventSubscription = null;
    } on FlutterError {
      _eventSubscription = null;
    }
  }

  void _handleEventError(Object error, StackTrace stackTrace) {
    if (error is MissingPluginException || error is FlutterError) {
      return;
    }
    developer.log(
      'DesktopNotificationBridge event stream error.',
      name: 'chat_client.desktop_notify_bridge',
      error: error,
      stackTrace: stackTrace,
    );
  }

  void _handleNativeEvent(Object? rawEvent) {
    if (_eventController.isClosed || rawEvent is! Map<Object?, Object?>) {
      return;
    }
    final type = _readString(rawEvent, 'type');
    if (type == null) {
      return;
    }
    final kind = switch (type) {
      'call_accepted' => DesktopNotificationEventKind.callAccepted,
      'call_declined' => DesktopNotificationEventKind.callDeclined,
      'notification_clicked' => DesktopNotificationEventKind.notificationClicked,
      'notification_closed' => DesktopNotificationEventKind.notificationClosed,
      _ => null,
    };
    if (kind == null) {
      return;
    }
    _eventController.add(
      DesktopNotificationEvent(
        kind: kind,
        callId: _readString(rawEvent, 'callId'),
        notificationId: _readString(rawEvent, 'notificationId'),
        conversationId: _readString(rawEvent, 'conversationId'),
        activationToken: _readString(rawEvent, 'activationToken'),
      ),
    );
  }

  String? _readString(Map<Object?, Object?> map, String key) {
    final value = map[key];
    return value is String && value.isNotEmpty ? value : null;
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

/// Riverpod provider exposing [DesktopNotificationBridge] and disposing its EventChannel stream.
final desktopNotificationBridgeProvider = Provider<DesktopNotificationBridge>((ref) {
  final bridge = DesktopNotificationBridge();
  ref.onDispose(() {
    unawaited(bridge.dispose());
  });
  return bridge;
});
