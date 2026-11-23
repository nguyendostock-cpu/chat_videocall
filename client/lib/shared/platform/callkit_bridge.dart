import 'dart:async';
import 'dart:developer' as developer;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Native CallKit / Telecom action received from OS call screen.
enum CallKitActionKind {
  answer,
  decline,
  end,
  muteToggled,
  audioRouteChanged,
}

/// Typed event forwarded from native CallKit / ConnectionService channel.
class CallKitActionEvent {
  const CallKitActionEvent({
    required this.kind,
    required this.callId,
    this.muted,
    this.audioRoute,
  });

  final CallKitActionKind kind;
  final String callId;
  final bool? muted;
  final String? audioRoute;
}

/// MethodChannel bridge for iOS CallKit & Android Telecom synchronization (`US-020`, `US-021`).
class CallKitBridge {
  CallKitBridge({
    MethodChannel channel = const MethodChannel('chat.videocall/callkit'),
  }) : _channel = channel;

  final MethodChannel _channel;
  final StreamController<CallKitActionEvent> _actionController =
      StreamController<CallKitActionEvent>.broadcast();
  bool _handlerRegistered = false;

  /// Stream of OS-initiated call actions (answer, decline, hangup, mute).
  Stream<CallKitActionEvent> get actions {
    _ensureMethodHandler();
    return _actionController.stream;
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
    await _invokeSafe<void>('reportOutgoingCall', <String, Object?>{
      'callId': callId,
      'calleeName': calleeName,
      'hasVideo': hasVideo,
    });
  }

  Future<void> reportCallConnected({required String callId}) async {
    await _invokeSafe<void>('reportCallConnected', <String, Object?>{'callId': callId});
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
    if (_handlerRegistered) {
      _channel.setMethodCallHandler(null);
      _handlerRegistered = false;
    }
    await _actionController.close();
  }

  void _ensureMethodHandler() {
    if (_handlerRegistered) {
      return;
    }
    _handlerRegistered = true;
    _channel.setMethodCallHandler(_handleNativeCall);
  }

  Future<Object?> _handleNativeCall(MethodCall call) async {
    final args = call.arguments;
    if (args is! Map<Object?, Object?>) {
      return null;
    }
    final callId = args['callId'];
    if (callId is! String || callId.isEmpty) {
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
    final muted = args['muted'] is bool ? args['muted']! as bool : null;
    final audioRoute = args['audioRoute'] is String ? args['audioRoute']! as String : null;
    _actionController.add(
      CallKitActionEvent(
        kind: kind,
        callId: callId,
        muted: muted,
        audioRoute: audioRoute,
      ),
    );
    return null;
  }

  Future<T?> _invokeSafe<T>(String method, Map<String, Object?> args) async {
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
