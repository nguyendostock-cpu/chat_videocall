import 'dart:async';
import 'dart:developer' as developer;
import 'dart:io';

import 'package:chat_client/shared/platform/android_call_models.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

export 'package:chat_client/shared/platform/android_call_models.dart'
    show AndroidCallEvent, AndroidCallEventKind, AndroidCallPermissionHealth;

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
    String? callerName,
    bool isGroup = false,
  }) async {
    if (!isAndroid) return;
    await _invokeSafe<void>('startCallForegroundService', <String, Object?>{
      'callId': callId,
      'hasVideo': hasVideo,
      if (callerName != null && callerName.isNotEmpty) 'callerName': callerName,
      'isGroup': isGroup,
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
    if (!isAndroid) return;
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
    if (_eventController.isClosed) return;
    final mapped = parseAndroidCallEvent(rawEvent);
    if (mapped != null) _eventController.add(mapped);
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
