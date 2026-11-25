import 'dart:async';
import 'dart:developer' as developer;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Native CallKit / PushKit action received from OS call screen or VoIP push delegate.
enum CallKitActionKind {
  answer,
  decline,
  end,
  muteToggled,
  audioRouteChanged,
  incomingPush,
  voipTokenUpdated,
}

/// Typed event forwarded from native CallKit / PushKit channel.
class CallKitActionEvent {
  const CallKitActionEvent({
    required this.kind,
    required this.callId,
    this.muted,
    this.audioRoute,
    this.conversationId,
    this.callerUserId,
    this.callerName,
    this.hasVideo,
    this.createdAtMs,
    this.voipToken,
    this.reason,
  });

  final CallKitActionKind kind;
  final String callId;
  final bool? muted;
  final String? audioRoute;
  final String? conversationId;
  final String? callerUserId;
  final String? callerName;
  final bool? hasVideo;
  final int? createdAtMs;
  final String? voipToken;
  final String? reason;
}

/// MethodChannel & EventChannel bridge for iOS CallKit & PushKit (`US-020`, `US-021`).
class CallKitBridge {
  CallKitBridge({
    MethodChannel channel = const MethodChannel('chat.videocall/callkit'),
    EventChannel eventChannel = const EventChannel('chat.videocall/callkit_events'),
    bool? isIosOverride,
  })  : _channel = channel,
        _eventChannel = eventChannel,
        _isIosOverride = isIosOverride;

  final MethodChannel _channel;
  final EventChannel _eventChannel;
  final bool? _isIosOverride;
  final StreamController<CallKitActionEvent> _actionController =
      StreamController<CallKitActionEvent>.broadcast();
  StreamSubscription<Object?>? _eventSubscription;
  bool _listenersRegistered = false;

  bool get isIos => _isIosOverride ?? (defaultTargetPlatform == TargetPlatform.iOS);

  /// Stream of OS-initiated call actions (answer, decline, hangup, mute, VoIP push/token).
  Stream<CallKitActionEvent> get actions {
    _ensureListeners();
    return _actionController.stream;
  }

  Future<String?> getVoipPushToken() {
    return _invokeSafe<String>('getVoipPushToken');
  }

  Future<void> reportIncomingCall({
    required String callId,
    required String callerName,
    required bool hasVideo,
  }) async {
    await _invokeSafe<void>('reportIncomingCall', <String, Object?>{
      'callId': callId,
      'callerName': callerName,
      'hasVideo': hasVideo,
    });
  }

  Future<void> reportOutgoingCall({
    required String callId,
    required String calleeName,
    required bool hasVideo,
  }) async {
    await _invokeSafe<void>('startOutgoingCall', <String, Object?>{
      'callId': callId,
      'calleeName': calleeName,
      'hasVideo': hasVideo,
    });
  }

  Future<void> reportCallConnected({required String callId}) async {
    await _invokeSafe<void>('markCallConnected', <String, Object?>{'callId': callId});
  }

  Future<void> endCall({
    required String callId,
    required String reason,
  }) async {
    await _invokeSafe<void>('endCall', <String, Object?>{
      'callId': callId,
      'reason': reason,
    });
  }

  Future<void> setMuted({
    required String callId,
    required bool muted,
  }) async {
    await _invokeSafe<void>('setMuted', <String, Object?>{
      'callId': callId,
      'muted': muted,
    });
  }

  Future<void> setAudioRoute({
    required String callId,
    required String route,
  }) async {
    await _invokeSafe<void>('setAudioRoute', <String, Object?>{
      'callId': callId,
      'route': route,
    });
  }

  Future<void> dispose() async {
    if (_listenersRegistered) {
      _channel.setMethodCallHandler(null);
      _listenersRegistered = false;
    }
    try {
      await _eventSubscription?.cancel();
    } on MissingPluginException {
      // Safe cleanup when native plugin is not attached in unit tests.
    } on PlatformException {
      // Safe cleanup on teardown.
    } on FlutterError {
      // Safe cleanup on teardown.
    }
    _eventSubscription = null;
    await _actionController.close();
  }

  void _ensureListeners() {
    if (!isIos || _listenersRegistered) {
      return;
    }
    _listenersRegistered = true;
    _channel.setMethodCallHandler(_handleNativeCall);
    _attachEventChannel();
  }

  void _attachEventChannel() {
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
        'CallKitBridge event channel subscribe failed.',
        name: 'chat_client.callkit_bridge',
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
      'CallKitBridge event stream error.',
      name: 'chat_client.callkit_bridge',
      error: error,
      stackTrace: stackTrace,
    );
  }

  void _handleNativeEvent(Object? rawEvent) {
    if (_actionController.isClosed || rawEvent is! Map<Object?, Object?>) {
      return;
    }
    final type = _readString(rawEvent, 'type');
    if (type == null) {
      return;
    }
    if (type == 'voip_token_updated') {
      final rawToken = rawEvent['token'];
      final token = rawToken is String ? rawToken : '';
      _actionController.add(
        CallKitActionEvent(
          kind: CallKitActionKind.voipTokenUpdated,
          callId: '',
          voipToken: token,
        ),
      );
      return;
    }
    final callId = _readString(rawEvent, 'callId');
    if (callId == null) {
      return;
    }
    final event = _mapNativeEvent(type: type, callId: callId, args: rawEvent);
    if (event != null) {
      _actionController.add(event);
    }
  }

  CallKitActionEvent? _mapNativeEvent({
    required String type,
    required String callId,
    required Map<Object?, Object?> args,
  }) {
    return switch (type) {
      'call_accepted' => CallKitActionEvent(
          kind: CallKitActionKind.answer,
          callId: callId,
        ),
      'call_declined' => CallKitActionEvent(
          kind: CallKitActionKind.decline,
          callId: callId,
          reason: _readString(args, 'reason'),
        ),
      'call_ended' => CallKitActionEvent(
          kind: CallKitActionKind.end,
          callId: callId,
          reason: _readString(args, 'reason') ?? 'NORMAL',
        ),
      'network_lost_timeout' => CallKitActionEvent(
          kind: CallKitActionKind.end,
          callId: callId,
          reason: 'NETWORK_LOST',
        ),
      'call_muted' => CallKitActionEvent(
          kind: CallKitActionKind.muteToggled,
          callId: callId,
          muted: _readBool(args, 'muted'),
        ),
      'audio_route_changed' => CallKitActionEvent(
          kind: CallKitActionKind.audioRouteChanged,
          callId: callId,
          audioRoute: _readString(args, 'audioRoute') ?? _readString(args, 'route'),
        ),
      'incoming_push' => CallKitActionEvent(
          kind: CallKitActionKind.incomingPush,
          callId: callId,
          conversationId: _readString(args, 'conversationId'),
          callerUserId: _readString(args, 'callerUserId') ?? _readString(args, 'caller_user_id'),
          callerName: _readString(args, 'callerName'),
          hasVideo: _readBool(args, 'hasVideo'),
          createdAtMs: _readInt(args, 'createdAtMs'),
        ),
      _ => null,
    };
  }

  Future<Object?> _handleNativeCall(MethodCall call) async {
    final args = call.arguments;
    if (args is! Map<Object?, Object?>) {
      return null;
    }
    final callId = _readString(args, 'callId');
    if (callId == null) {
      return null;
    }
    final kind = switch (call.method) {
      'onAnswer' => CallKitActionKind.answer,
      'onDecline' => CallKitActionKind.decline,
      'onEndCall' => CallKitActionKind.end,
      'onMuteToggled' => CallKitActionKind.muteToggled,
      'onAudioRouteChanged' => CallKitActionKind.audioRouteChanged,
      _ => null,
    };
    if (kind == null || _actionController.isClosed) {
      return null;
    }
    _actionController.add(
      CallKitActionEvent(
        kind: kind,
        callId: callId,
        muted: _readBool(args, 'muted'),
        audioRoute: _readString(args, 'audioRoute'),
        reason: _readString(args, 'reason'),
      ),
    );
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
    if (value is int) {
      return value;
    }
    if (value is num) {
      return value.toInt();
    }
    return null;
  }

  Future<T?> _invokeSafe<T>(String method, [Map<String, Object?>? args]) async {
    if (!isIos) {
      return null;
    }
    try {
      return await _channel.invokeMethod<T>(method, args);
    } on MissingPluginException {
      return null;
    } on PlatformException catch (error, stackTrace) {
      developer.log(
        'CallKitBridge.$method failed.',
        name: 'chat_client.callkit_bridge',
        error: error,
        stackTrace: stackTrace,
      );
      return null;
    } on FlutterError {
      return null;
    }
  }
}

/// Provides the shared [CallKitBridge] instance and closes its stream controller on dispose.
final callKitBridgeProvider = Provider<CallKitBridge>((ref) {
  final bridge = CallKitBridge();
  ref.onDispose(() {
    unawaited(bridge.dispose());
  });
  return bridge;
});
