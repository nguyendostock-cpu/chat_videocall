import 'dart:developer' as developer;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Result returned by native WebRTC session setup containing SDP and 0-copy native Texture IDs.
class WebRtcSessionResult {
  const WebRtcSessionResult({
    required this.sdp,
    this.localTextureId,
    this.remoteTextureId,
  });

  final String sdp;
  final int? localTextureId;
  final int? remoteTextureId;
}

/// MethodChannel bridge for zero-copy native WebRTC media & Texture IDs (`US-018`, `US-019`).
class WebRtcMediaBridge {
  WebRtcMediaBridge({
    MethodChannel channel = const MethodChannel('chat.videocall/webrtc_media'),
  }) : _channel = channel;

  final MethodChannel _channel;

  Future<WebRtcSessionResult> createOffer({
    required String callId,
    required bool videoEnabled,
    required List<Map<String, Object?>> iceServers,
  }) async {
    final raw = await _invokeMap('createOffer', <String, Object?>{
      'callId': callId,
      'videoEnabled': videoEnabled,
      'iceServers': iceServers,
    });
    return _parseSessionResult(raw, fallbackSdp: 'v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\n');
  }

  Future<WebRtcSessionResult> createAnswer({
    required String callId,
    required String remoteSdpOffer,
    required bool videoEnabled,
    required List<Map<String, Object?>> iceServers,
  }) async {
    final raw = await _invokeMap('createAnswer', <String, Object?>{
      'callId': callId,
      'remoteSdpOffer': remoteSdpOffer,
      'videoEnabled': videoEnabled,
      'iceServers': iceServers,
    });
    return _parseSessionResult(raw, fallbackSdp: 'v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\n');
  }

  Future<void> setRemoteDescription({
    required String callId,
    required String sdp,
    required bool isOffer,
  }) async {
    await _invokeVoid('setRemoteDescription', <String, Object?>{
      'callId': callId,
      'sdp': sdp,
      'isOffer': isOffer,
    });
  }

  Future<void> addIceCandidate({
    required String callId,
    required String candidate,
    required String sdpMid,
    required int sdpMlineIndex,
  }) async {
    await _invokeVoid('addIceCandidate', <String, Object?>{
      'callId': callId,
      'candidate': candidate,
      'sdpMid': sdpMid,
      'sdpMlineIndex': sdpMlineIndex,
    });
  }

  Future<void> setMicMuted({
    required String callId,
    required bool muted,
  }) async {
    await _invokeVoid('setMicMuted', <String, Object?>{
      'callId': callId,
      'muted': muted,
    });
  }

  Future<void> setCameraEnabled({
    required String callId,
    required bool enabled,
  }) async {
    await _invokeVoid('setCameraEnabled', <String, Object?>{
      'callId': callId,
      'enabled': enabled,
    });
  }

  Future<bool> switchCamera({required String callId}) async {
    final raw = await _invokeBool('switchCamera', <String, Object?>{'callId': callId});
    return raw ?? false;
  }

  Future<void> setAudioRoute({
    required String callId,
    required String route,
  }) async {
    await _invokeVoid('setAudioRoute', <String, Object?>{
      'callId': callId,
      'route': route,
    });
  }

  Future<String?> createIceRestartOffer({required String callId}) async {
    final raw = await _invokeMap('createIceRestartOffer', <String, Object?>{'callId': callId});
    final sdp = raw?['sdp'];
    return sdp is String && sdp.isNotEmpty ? sdp : null;
  }

  Future<void> disposeSession({required String callId}) async {
    await _invokeVoid('disposeSession', <String, Object?>{'callId': callId});
  }

  WebRtcSessionResult _parseSessionResult(
    Map<Object?, Object?>? raw, {
    required String fallbackSdp,
  }) {
    if (raw == null) {
      return WebRtcSessionResult(sdp: fallbackSdp);
    }
    final rawSdp = raw['sdp'];
    final localTex = raw['localTextureId'];
    final remoteTex = raw['remoteTextureId'];
    return WebRtcSessionResult(
      sdp: rawSdp is String && rawSdp.isNotEmpty ? rawSdp : fallbackSdp,
      localTextureId: localTex is int ? localTex : null,
      remoteTextureId: remoteTex is int ? remoteTex : null,
    );
  }

  Future<Map<Object?, Object?>?> _invokeMap(String method, Map<String, Object?> args) async {
    try {
      return await _channel.invokeMethod<Map<Object?, Object?>>(method, args);
    } on MissingPluginException {
      return null;
    } on PlatformException catch (error, stackTrace) {
      developer.log(
        'WebRtcMediaBridge.$method failed.',
        name: 'chat_client.webrtc_media_bridge',
        error: error,
        stackTrace: stackTrace,
      );
      return null;
    } on FlutterError {
      return null;
    }
  }

  Future<bool?> _invokeBool(String method, Map<String, Object?> args) async {
    try {
      return await _channel.invokeMethod<bool>(method, args);
    } on MissingPluginException {
      return null;
    } on PlatformException catch (error, stackTrace) {
      developer.log(
        'WebRtcMediaBridge.$method failed.',
        name: 'chat_client.webrtc_media_bridge',
        error: error,
        stackTrace: stackTrace,
      );
      return null;
    } on FlutterError {
      return null;
    }
  }

  Future<void> _invokeVoid(String method, Map<String, Object?> args) async {
    try {
      await _channel.invokeMethod<void>(method, args);
    } on MissingPluginException {
      return;
    } on PlatformException catch (error, stackTrace) {
      developer.log(
        'WebRtcMediaBridge.$method failed.',
        name: 'chat_client.webrtc_media_bridge',
        error: error,
        stackTrace: stackTrace,
      );
    } on FlutterError {
      return;
    }
  }
}

/// Riverpod provider exposing [WebRtcMediaBridge].
final webRtcMediaBridgeProvider = Provider<WebRtcMediaBridge>((ref) => WebRtcMediaBridge());
