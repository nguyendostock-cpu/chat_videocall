import 'dart:async';
import 'dart:developer' as developer;

import 'package:chat_client/shared/platform/screen_share_codec.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

export 'package:chat_client/shared/platform/screen_share_models.dart';

/// MethodChannel & EventChannel bridge for 5-OS screen sharing (`chat.videocall/screen_share`).
class ScreenShareBridge {
  ScreenShareBridge({
    MethodChannel channel = const MethodChannel('chat.videocall/screen_share'),
    EventChannel eventChannel = const EventChannel('chat.videocall/screen_share_events'),
    TargetPlatform? platformOverride,
  })  : _channel = channel,
        _eventChannel = eventChannel,
        _platformOverride = platformOverride;

  final MethodChannel _channel;
  final EventChannel _eventChannel;
  final TargetPlatform? _platformOverride;
  final StreamController<ScreenShareNativeEvent> _eventController =
      StreamController<ScreenShareNativeEvent>.broadcast();
  StreamSubscription<Object?>? _eventSubscription;
  bool _listenerRegistered = false;

  TargetPlatform get targetPlatform => _platformOverride ?? defaultTargetPlatform;

  /// Broadcast stream of native screen-share lifecycle events (`screen_share_stopped`, `portal_*`).
  Stream<ScreenShareNativeEvent> get events {
    _ensureEventListener();
    return _eventController.stream;
  }

  /// Checks preflight screen-capture permission (e.g. macOS `CGPreflightScreenCaptureAccess`).
  Future<ScreenSharePreflightResult> preflightPermission() async {
    try {
      final raw = await _channel.invokeMethod<Object?>('preflightPermission');
      return ScreenShareChannelCodec.parsePreflightResult(
        raw,
        targetPlatform.name,
        isMacOs: targetPlatform == TargetPlatform.macOS,
      );
    } on MissingPluginException {
      return ScreenSharePreflightResult(
        granted: targetPlatform != TargetPlatform.macOS,
        requiresRestart: targetPlatform == TargetPlatform.macOS,
        canOpenSettings: targetPlatform == TargetPlatform.macOS,
        platform: targetPlatform.name,
      );
    } on PlatformException catch (error) {
      return ScreenSharePreflightResult(
        granted: false,
        requiresRestart: error.code == 'MACOS_TCC_DENIED',
        canOpenSettings: true,
        platform: targetPlatform.name,
        errorCode: error.code,
        missingPackages: ScreenSharePayloadParser.extractStringList(
          error.details,
          'missingPackages',
        ),
        detail: error.message,
      );
    } on FlutterError {
      return ScreenSharePreflightResult(
        granted: targetPlatform != TargetPlatform.macOS,
        platform: targetPlatform.name,
      );
    }
  }

  /// Requests OS screen-capture permission (e.g. Android 14+ `mediaProjection` consent dialog).
  Future<bool> requestPermission({String? callId, String? roomId}) async {
    try {
      final raw = await _channel.invokeMethod<Object?>('requestPermission', <String, Object?>{
        if (callId != null && callId.isNotEmpty) 'callId': callId,
        if (roomId != null && roomId.isNotEmpty) 'roomId': roomId,
      });
      if (raw is bool) return raw;
      if (raw is Map<Object?, Object?>) {
        return ScreenSharePayloadParser.readBool(raw, 'granted') ??
            ScreenSharePayloadParser.readBool(raw, 'allowed') ??
            false;
      }
      return false;
    } on MissingPluginException {
      return false;
    } on PlatformException catch (error, stackTrace) {
      developer.log(
        'ScreenShareBridge.requestPermission rejected: ${error.code}.',
        name: 'chat_client.screen_share_bridge',
        error: error,
        stackTrace: stackTrace,
      );
      return false;
    } on FlutterError {
      return false;
    }
  }

  /// Opens OS System Settings for screen-capture permissions; accepts `bool` or `Map` return.
  Future<bool> openSystemSettings({String target = 'screen_capture'}) async {
    try {
      final raw = await _channel.invokeMethod<Object?>(
        'openSystemSettings',
        <String, Object?>{'target': target},
      );
      if (raw is bool) return raw;
      if (raw is Map<Object?, Object?>) {
        return ScreenSharePayloadParser.readBool(raw, 'opened') ??
            ScreenSharePayloadParser.readBool(raw, 'granted') ??
            true;
      }
      return false;
    } on MissingPluginException {
      return false;
    } on PlatformException catch (error, stackTrace) {
      developer.log(
        'ScreenShareBridge.openSystemSettings failed: ${error.code}.',
        name: 'chat_client.screen_share_bridge',
        error: error,
        stackTrace: stackTrace,
      );
      return false;
    } on FlutterError {
      return false;
    }
  }

  /// Restarts the application cleanly so newly granted macOS TCC permissions take effect.
  Future<bool> restartApp() async {
    final result = await _invokeBool('restartApp');
    return result ?? false;
  }

  /// Lists displays and windows with Per-Monitor DPI scaling percentages (`US-028`).
  Future<List<ScreenShareSourceDescriptor>> listSources() async {
    try {
      final raw = await _channel.invokeMethod<Object?>('listSources');
      return ScreenShareChannelCodec.parseSourceList(raw);
    } on MissingPluginException {
      return const <ScreenShareSourceDescriptor>[];
    } on PlatformException catch (error, stackTrace) {
      developer.log(
        'ScreenShareBridge.listSources failed: ${error.code}.',
        name: 'chat_client.screen_share_bridge',
        error: error,
        stackTrace: stackTrace,
      );
      return const <ScreenShareSourceDescriptor>[];
    } on FlutterError {
      return const <ScreenShareSourceDescriptor>[];
    }
  }

  /// Starts native capture clamped to `contentHint: "detail"`, `5..=15 fps`, `200..=800 kbps`.
  Future<ScreenShareStartResult?> startScreenShare({
    String? sourceId,
    String? callId,
    String? roomId,
    int targetFps = 12,
    int targetBitrateKbps = 450,
    bool preferCrispText = true,
  }) async {
    final clampedFps = targetFps.clamp(kMinScreenShareFps, kMaxScreenShareFps);
    final clampedBitrate = targetBitrateKbps.clamp(
      kMinScreenShareBitrateKbps,
      kMaxScreenShareBitrateKbps,
    );
    final args = <String, Object?>{
      if (sourceId != null && sourceId.isNotEmpty) 'sourceId': sourceId,
      if (callId != null && callId.isNotEmpty) 'callId': callId,
      if (roomId != null && roomId.isNotEmpty) 'roomId': roomId,
      'contentHint': 'detail',
      'minFps': kMinScreenShareFps,
      'maxFps': kMaxScreenShareFps,
      'targetFps': clampedFps,
      'minBitrateKbps': kMinScreenShareBitrateKbps,
      'maxBitrateKbps': kMaxScreenShareBitrateKbps,
      'targetBitrateKbps': clampedBitrate,
      'preferCrispText': preferCrispText,
    };
    try {
      final raw = await _channel.invokeMethod<Object?>('startScreenShare', args);
      return ScreenShareChannelCodec.parseStartResult(
        raw,
        fallbackSourceId: sourceId ?? '',
        fallbackFps: clampedFps,
        fallbackBitrate: clampedBitrate,
      );
    } on MissingPluginException {
      return null;
    } on PlatformException catch (error) {
      if (error.code == 'PORTAL_CANCELED' || error.code == 'USER_CANCELED') {
        return const ScreenShareStartResult(sourceId: '', canceled: true);
      }
      return ScreenShareStartResult(
        sourceId: sourceId ?? '',
        errorCode: error.code,
        missingPackages: ScreenSharePayloadParser.extractStringList(
          error.details,
          'missingPackages',
        ),
        installCommand: ScreenSharePayloadParser.extractString(error.details, 'installCommand'),
      );
    } on FlutterError {
      return null;
    }
  }

  /// Stops native screen-capture session and releases associated capture resources.
  Future<bool> stopScreenShare({String? sourceId, int? textureId}) async {
    final result = await _invokeBool('stopScreenShare', <String, Object?>{
      if (sourceId != null && sourceId.isNotEmpty) 'sourceId': sourceId,
      if (textureId != null) 'textureId': textureId,
    });
    return result ?? false;
  }

  /// Cancels EventChannel subscription and closes broadcast stream cleanly.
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
    } on PlatformException {
      _eventSubscription = null;
    } on FlutterError {
      _eventSubscription = null;
    }
  }

  void _handleEventError(Object error, StackTrace stackTrace) {
    if (error is MissingPluginException || error is FlutterError) return;
    developer.log(
      'ScreenShareBridge event stream error.',
      name: 'chat_client.screen_share_bridge',
      error: error,
      stackTrace: stackTrace,
    );
  }

  void _handleNativeEvent(Object? rawEvent) {
    if (_eventController.isClosed) return;
    final mapped = ScreenSharePayloadParser.parseNativeEvent(rawEvent);
    if (mapped != null) _eventController.add(mapped);
  }

  Future<bool?> _invokeBool(String method, [Map<String, Object?>? args]) async {
    try {
      return await _channel.invokeMethod<bool>(method, args);
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    } on FlutterError {
      return null;
    }
  }
}

/// Riverpod provider exposing [ScreenShareBridge] and disposing its EventChannel stream.
final screenShareBridgeProvider = Provider<ScreenShareBridge>((ref) {
  final bridge = ScreenShareBridge();
  ref.onDispose(() {
    unawaited(bridge.dispose());
  });
  return bridge;
});
