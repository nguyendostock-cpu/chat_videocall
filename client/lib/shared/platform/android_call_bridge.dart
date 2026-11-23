import 'dart:developer' as developer;
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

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

/// MethodChannel bridge for Android 14+ FGS, Full-Screen Intent, and OEM Battery checks (`US-022`).
class AndroidCallBridge {
  AndroidCallBridge({
    MethodChannel channel = const MethodChannel('chat.videocall/android_call'),
    bool? isAndroidOverride,
  })  : _channel = channel,
        _isAndroidOverride = isAndroidOverride;

  final MethodChannel _channel;
  final bool? _isAndroidOverride;

  bool get isAndroid => _isAndroidOverride ?? Platform.isAndroid;

  Future<bool> hasPostNotificationsPermission() async {
    if (!isAndroid) {
      return true;
    }
    return await _invokeBool('hasPostNotificationsPermission') ?? false;
  }

  Future<void> openNotificationSettings() async {
    if (!isAndroid) {
      return;
    }
    await _invokeVoid('openNotificationSettings');
  }

  Future<bool> canUseFullScreenIntent() async {
    if (!isAndroid) {
      return true;
    }
    return await _invokeBool('canUseFullScreenIntent') ?? false;
  }

  Future<void> openFullScreenIntentSettings() async {
    if (!isAndroid) {
      return;
    }
    await _invokeVoid('openFullScreenIntentSettings');
  }

  Future<bool> isIgnoringBatteryOptimizations() async {
    if (!isAndroid) {
      return true;
    }
    return await _invokeBool('isIgnoringBatteryOptimizations') ?? false;
  }

  Future<void> openBatterySettings() async {
    if (!isAndroid) {
      return;
    }
    await _invokeVoid('openBatterySettings');
  }

  Future<void> startCallForegroundService({
    required String callId,
    required bool hasVideo,
  }) async {
    if (!isAndroid) {
      return;
    }
    await _invokeVoid(
      'startCallForegroundService',
      <String, Object?>{'callId': callId, 'hasVideo': hasVideo},
    );
  }

  Future<void> stopCallForegroundService({required String callId}) async {
    if (!isAndroid) {
      return;
    }
    await _invokeVoid('stopCallForegroundService', <String, Object?>{'callId': callId});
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

  Future<bool?> _invokeBool(String method) async {
    try {
      return await _channel.invokeMethod<bool>(method);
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

  Future<void> _invokeVoid(String method, [Map<String, Object?>? args]) async {
    try {
      await _channel.invokeMethod<void>(method, args);
    } on MissingPluginException {
      return;
    } on PlatformException catch (error, stackTrace) {
      developer.log(
        'AndroidCallBridge.$method failed.',
        name: 'chat_client.android_call_bridge',
        error: error,
        stackTrace: stackTrace,
      );
    } on FlutterError {
      return;
    }
  }
}

/// Riverpod provider exposing [AndroidCallBridge].
final androidCallBridgeProvider = Provider<AndroidCallBridge>((ref) => AndroidCallBridge());
