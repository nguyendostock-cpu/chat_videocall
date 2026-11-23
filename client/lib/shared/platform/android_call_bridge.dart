import 'dart:async';
import 'dart:developer' as developer;
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Event kinds emitted over `chat.videocall/android_call_events` (`US-022`).
enum AndroidCallEventKind {
  callAccepted,
  callDeclined,
  callEnded,
  telecomDisconnected,
  incomingPush,
  incomingUiOpened,
  telecomAudioState,
}

/// Typed event forwarded from Android FGS, IncomingCallPushService, and Telecom ConnectionService.
class AndroidCallEvent {
  const AndroidCallEvent({
    required this.kind,
    required this.callId,
    this.conversationId,
    this.callerUserId,
    this.callerName,
    this.hasVideo,
    this.createdAtMs,
    this.reason,
    this.muted,
    this.audioRoute,
    this.fullScreenAllowed,
  });

  final AndroidCallEventKind kind;
  final String callId;
  final String? conversationId;
  final String? callerUserId;
  final String? callerName;
  final bool? hasVideo;
  final int? createdAtMs;
  final String? reason;
  final bool? muted;
  final String? audioRoute;
  final bool? fullScreenAllowed;
}

/// Snapshot of Android 14+ call notification and battery optimization permissions (`US-022`).
class AndroidCallPermissionHealth {
  const AndroidCallPermissionHealth({
    required this.isAndroid,
    required this.hasPostNotifications,
    required this.canUseFullScreenIntent,
    required this.isIgnoringBatteryOptimizations,
  });

  final bool isAndroid;
  final bool hasPostNotifications;
  final bool canUseFullScreenIntent;
  final bool isIgnoringBatteryOptimizations;

  bool get allGranted =>
      !isAndroid ||
      (hasPostNotifications && canUseFullScreenIntent && isIgnoringBatteryOptimizations);
}

/// MethodChannel & EventChannel bridge for Android 14+ FGS, FSI, Battery, and Telecom (`US-022`).
class AndroidCallBridge {
  AndroidCallBridge({
    MethodChannel channel = const MethodChannel('chat.videocall/android_call'),
    EventChannel eventChannel = const EventChannel('chat.videocall/android_call_events'),
    bool? isAndroidOverride,
  })  : _channel = channel,
        _eventChannel = eventChannel,
        _isAndroidOverride = isAndroidOverride;

  final MethodChannel _channel;
  final EventChannel _eventChannel;
  final bool? _isAndroidOverride;
  final StreamController<AndroidCallEvent> _eventController =
      StreamController<AndroidCallEvent>.broadcast();
  StreamSubscription<Object?>? _eventSubscription;
  bool _listenerRegistered = false;

  bool get isAndroid => _isAndroidOverride ?? Platform.isAndroid;

  /// Stream of Android OS call notification and Telecom ConnectionService events.
  Stream<AndroidCallEvent> get events {
    _ensureEventListener();
    return _eventController.stream;
  }

  Future<bool> hasPostNotificationsPermission() async {
    if (!isAndroid) return true;
    return await _invokeSafe<bool>('hasNotificationPermission') ?? false;
  }

  Future<void> openNotificationSettings() async {
    if (!isAndroid) return;
    await _invokeSafe<void>('openNotificationSettings');
  }

  Future<bool> canUseFullScreenIntent() async {
    if (!isAndroid) return true;
    return await _invokeSafe<bool>('canUseFullScreenIntent') ?? false;
  }

  Future<void> openFullScreenIntentSettings() async {
    if (!isAndroid) return;
    await _invokeSafe<void>('openFullScreenIntentSettings');
  }

  Future<bool> isIgnoringBatteryOptimizations() async {
    if (!isAndroid) return true;
    return await _invokeSafe<bool>('isIgnoringBatteryOptimizations') ?? false;
  }

  Future<void> openBatterySettings() async {
    if (!isAndroid) return;
    await _invokeSafe<void>('openBatterySettings');
  }

  Future<void> startCallForegroundService({
    required String callId,
    required bool hasVideo,
  }) async {
    if (!isAndroid) return;
    await _invokeSafe<void>('startCallForegroundService', <String, Object?>{
      'callId': callId,
      'hasVideo': hasVideo,
    });
  }

  Future<void> stopCallForegroundService({required String callId}) async {
    if (!isAndroid) return;
    await _invokeSafe<void>('stopCallForegroundService', <String, Object?>{'callId': callId});
  }

  Future<bool> registerTelecomConnection({
    required String callId,
    required String callerName,
    required bool isOutgoing,
  }) async {
    if (!isAndroid) return false;
    return await _invokeSafe<bool>('registerTelecomConnection', <String, Object?>{
          'callId': callId,
          'callerName': callerName,
          'isOutgoing': isOutgoing,
        }) ??
        false;
  }

  Future<bool> endTelecomConnection({
    required String callId,
    String reason = 'normal',
  }) async {
    if (!isAndroid) return false;
    return await _invokeSafe<bool>('endTelecomConnection', <String, Object?>{
          'callId': callId,
          'reason': reason,
        }) ??
        false;
  }

  Future<bool> showIncomingCallNotification({
    required String callId,
    required String conversationId,
    required String callerName,
    required bool hasVideo,
    int? createdAtMs,
  }) async {
    if (!isAndroid) return false;
    return await _invokeSafe<bool>('showIncomingCallNotification', <String, Object?>{
          'callId': callId,
          'conversationId': conversationId,
          'callerName': callerName,
          'hasVideo': hasVideo,
          if (createdAtMs != null) 'createdAtMs': createdAtMs,
        }) ??
        false;
  }

  Future<bool> dismissIncomingCallNotification({required String callId}) async {
    if (!isAndroid) return false;
    return await _invokeSafe<bool>(
          'dismissIncomingCallNotification',
          <String, Object?>{'callId': callId},
        ) ??
        false;
  }

  Future<AndroidCallPermissionHealth> checkPermissionHealth() async {
    if (!isAndroid) {
      return const AndroidCallPermissionHealth(
        isAndroid: false,
        hasPostNotifications: true,
        canUseFullScreenIntent: true,
        isIgnoringBatteryOptimizations: true,
      );
    }
    final results = await Future.wait<bool>(<Future<bool>>[
      hasPostNotificationsPermission(),
      canUseFullScreenIntent(),
      isIgnoringBatteryOptimizations(),
    ]);
    return AndroidCallPermissionHealth(
      isAndroid: true,
      hasPostNotifications: results[0],
      canUseFullScreenIntent: results[1],
      isIgnoringBatteryOptimizations: results[2],
    );
  }

  Future<void> dispose() async {
    _listenerRegistered = false;
    try {
      await _eventSubscription?.cancel();
    } on Object {
      // Safe cleanup when native EventChannel plugin is absent during teardown.
    }
    _eventSubscription = null;
    await _eventController.close();
  }

  void _ensureEventListener() {
    if (_listenerRegistered) return;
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
        'AndroidCallBridge event channel subscribe failed.',
        name: 'chat_client.android_call_bridge',
        error: error,
        stackTrace: stackTrace,
      );
      _eventSubscription = null;
    } on FlutterError {
      _eventSubscription = null;
    }
  }

  void _handleEventError(Object error, StackTrace stackTrace) {
    if (error is MissingPluginException || error is FlutterError) return;
    developer.log(
      'AndroidCallBridge event stream error.',
      name: 'chat_client.android_call_bridge',
      error: error,
      stackTrace: stackTrace,
    );
  }

  void _handleNativeEvent(Object? rawEvent) {
    if (_eventController.isClosed || rawEvent is! Map<Object?, Object?>) return;
    final type = _readString(rawEvent, 'type');
    final callId = _readString(rawEvent, 'callId');
    if (type == null || callId == null) return;
    final mapped = switch (type) {
      'call_accepted' => AndroidCallEvent(
          kind: AndroidCallEventKind.callAccepted,
          callId: callId,
          conversationId: _readString(rawEvent, 'conversationId'),
        ),
      'call_declined' => AndroidCallEvent(
          kind: AndroidCallEventKind.callDeclined,
          callId: callId,
          reason: _readString(rawEvent, 'reason'),
        ),
      'call_ended' => AndroidCallEvent(
          kind: AndroidCallEventKind.callEnded,
          callId: callId,
          reason: _readString(rawEvent, 'reason') ?? 'NORMAL',
        ),
      'telecom_disconnected' => AndroidCallEvent(
          kind: AndroidCallEventKind.telecomDisconnected,
          callId: callId,
          reason: _readString(rawEvent, 'reason') ?? 'NORMAL',
        ),
      'incoming_push' => AndroidCallEvent(
          kind: AndroidCallEventKind.incomingPush,
          callId: callId,
          conversationId: _readString(rawEvent, 'conversationId'),
          callerUserId:
              _readString(rawEvent, 'callerUserId') ?? _readString(rawEvent, 'caller_user_id'),
          callerName: _readString(rawEvent, 'callerName'),
          hasVideo: _readBool(rawEvent, 'hasVideo'),
          createdAtMs: _readInt(rawEvent, 'createdAtMs'),
          fullScreenAllowed: _readBool(rawEvent, 'fullScreenAllowed'),
        ),
      'incoming_ui_opened' => AndroidCallEvent(
          kind: AndroidCallEventKind.incomingUiOpened,
          callId: callId,
          conversationId: _readString(rawEvent, 'conversationId'),
          callerUserId:
              _readString(rawEvent, 'callerUserId') ?? _readString(rawEvent, 'caller_user_id'),
          callerName: _readString(rawEvent, 'callerName'),
          hasVideo: _readBool(rawEvent, 'hasVideo'),
        ),
      'telecom_audio_state' => AndroidCallEvent(
          kind: AndroidCallEventKind.telecomAudioState,
          callId: callId,
          muted: _readBool(rawEvent, 'muted'),
          audioRoute: _parseAudioRoute(rawEvent['route']),
        ),
      _ => null,
    };
    if (mapped != null) _eventController.add(mapped);
  }

  String? _parseAudioRoute(Object? rawRoute) {
    if (rawRoute is String && rawRoute.isNotEmpty) return rawRoute;
    if (rawRoute is int) {
      return switch (rawRoute) {
        8 => 'speaker',
        2 => 'bluetooth',
        1 || 4 => 'earpiece',
        _ => null,
      };
    }
    return null;
  }

  String? _readString(Map<Object?, Object?> map, String key) {
    final value = map[key];
    return value is String && value.isNotEmpty ? value : null;
  }

  bool? _readBool(Map<Object?, Object?> map, String key) {
    final value = map[key];
    return value is bool ? value : null;
  }

  int? _readInt(Map<Object?, Object?> map, String key) {
    final value = map[key];
    return value is int ? value : (value is num ? value.toInt() : null);
  }

  Future<T?> _invokeSafe<T>(String method, [Map<String, Object?>? args]) async {
    try {
      return await _channel.invokeMethod<T>(method, args);
    } on MissingPluginException {
      return null;
    } on PlatformException catch (error, stackTrace) {
      developer.log(
        'AndroidCallBridge.$method failed.',
        name: 'chat_client.android_call_bridge',
        error: error,
        stackTrace: stackTrace,
      );
      return null;
    } on FlutterError {
      return null;
    }
  }
}

/// Riverpod provider exposing [AndroidCallBridge] and disposing its EventChannel stream.
final androidCallBridgeProvider = Provider<AndroidCallBridge>((ref) {
  final bridge = AndroidCallBridge();
  ref.onDispose(() {
    unawaited(bridge.dispose());
  });
  return bridge;
});
