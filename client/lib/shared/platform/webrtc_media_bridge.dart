import 'dart:developer' as developer;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

const String _kFallbackDtlsFingerprint = '00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:'
    '00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF';

const String _kFallbackOpusFmtp =
    'minptime=10;ptime=20;useinbandfec=1;usedtx=1;stereo=0;sprop-stereo=0;maxaveragebitrate=24000';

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

  Future<int?> createRendererTexture({
    int width = 640,
    int height = 360,
  }) {
    return _invokeInt('createRendererTexture', <String, Object?>{
      'width': width,
      'height': height,
    });
  }

  Future<bool> disposeRendererTexture({required int textureId}) async {
    final raw = await _invokeBool('disposeRendererTexture', <String, Object?>{
      'textureId': textureId,
    });
    return raw ?? false;
  }

  /// Allocates a bounded batch of zero-copy renderer textures for group calls (`<= 16` tiles, `1..=4096`).
  Future<List<int>> createMultiRendererTextures({
    required int count,
    int width = 320,
    int height = 180,
  }) async {
    final safeCount = count.clamp(0, 16);
    final safeWidth = width.clamp(1, 4096);
    final safeHeight = height.clamp(1, 4096);
    final allocated = <int>[];
    for (var i = 0; i < safeCount; i++) {
      final textureId = await createRendererTexture(width: safeWidth, height: safeHeight);
      if (textureId != null) {
        allocated.add(textureId);
      }
    }
    return allocated;
  }

  /// Releases all provided native renderer texture IDs cleanly when leaving or shrinking a call.
  Future<void> disposeRendererTextures(Iterable<int> textureIds) async {
    for (final textureId in textureIds) {
      await disposeRendererTexture(textureId: textureId);
    }
  }

  Future<bool> rebindSession({
    required String fromCallId,
    required String toCallId,
  }) async {
    final raw = await _invokeBool('rebindSession', <String, Object?>{
      'fromCallId': fromCallId,
      'toCallId': toCallId,
    });
    return raw ?? false;
  }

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
    return _parseSessionResult(
      raw,
      fallbackSdp: _buildFallbackSdp(isAnswer: false, videoEnabled: videoEnabled),
    );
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
    return _parseSessionResult(
      raw,
      fallbackSdp: _buildFallbackSdp(isAnswer: true, videoEnabled: videoEnabled),
    );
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

  Future<String> createIceRestartAnswer({
    required String callId,
    required String remoteSdpOffer,
  }) async {
    final raw = await _invokeMap('createIceRestartAnswer', <String, Object?>{
      'callId': callId,
      'remoteSdpOffer': remoteSdpOffer,
    });
    final sdp = raw?['sdp'];
    if (sdp is String && sdp.isNotEmpty) {
      return sdp;
    }
    return _buildFallbackSdp(
      isAnswer: true,
      videoEnabled: remoteSdpOffer.contains('m=video'),
    );
  }

  Future<void> disposeSession({required String callId}) async {
    await _invokeVoid('disposeSession', <String, Object?>{'callId': callId});
  }

  String _buildFallbackSdp({
    required bool isAnswer,
    required bool videoEnabled,
  }) {
    final setup = isAnswer ? 'active' : 'actpass';
    final buffer = StringBuffer()
      ..write('v=0\r\n')
      ..write('o=- 0 2 IN IP4 127.0.0.1\r\n')
      ..write('s=-\r\n')
      ..write('t=0 0\r\n')
      ..write('a=ice-ufrag:chatfallback\r\n')
      ..write('a=ice-pwd:chatfallbackpassword0123456789\r\n')
      ..write('a=fingerprint:sha-256 $_kFallbackDtlsFingerprint\r\n')
      ..write('a=setup:$setup\r\n')
      ..write('m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n')
      ..write('c=IN IP4 0.0.0.0\r\n')
      ..write('a=rtpmap:111 opus/48000/2\r\n')
      ..write('a=fmtp:111 $_kFallbackOpusFmtp\r\n');
    if (videoEnabled) {
      buffer
        ..write('m=video 9 UDP/TLS/RTP/SAVPF 96 98\r\n')
        ..write('c=IN IP4 0.0.0.0\r\n')
        ..write('a=rtpmap:96 VP9/90000\r\n')
        ..write('a=rtpmap:98 H264/90000\r\n');
    }
    return buffer.toString();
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
      localTextureId: _asInt(localTex),
      remoteTextureId: _asInt(remoteTex),
    );
  }

  int? _asInt(Object? value) {
    if (value is int) {
      return value;
    }
    if (value is num) {
      return value.toInt();
    }
    return null;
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

  Future<int?> _invokeInt(String method, Map<String, Object?> args) async {
    try {
      final raw = await _channel.invokeMethod<Object?>(method, args);
      return _asInt(raw);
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
