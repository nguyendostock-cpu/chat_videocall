import 'dart:convert';

import 'package:chat_client/entities/call/call_entities.dart';

/// Parsed JSON payload extracted safely without `dynamic` calls from [CallSignalEventDto].
class ParsedCallSignalPayload {
  const ParsedCallSignalPayload({
    this.conversationId,
    this.callerUserId,
    this.callerDisplayName,
    this.mediaKind,
    this.sdp,
    this.isOffer = false,
    this.isAnswer = false,
    this.candidate,
    this.sdpMid,
    this.sdpMlineIndex,
    this.reason,
    this.winningDeviceId,
    this.audioFirstFallbackActive,
    this.micMuted,
    this.cameraEnabled,
    this.screenShareActive,
  });

  final String? conversationId;
  final String? callerUserId;
  final String? callerDisplayName;
  final CallMediaKind? mediaKind;
  final String? sdp;
  final bool isOffer;
  final bool isAnswer;
  final String? candidate;
  final String? sdpMid;
  final int? sdpMlineIndex;
  final String? reason;
  final String? winningDeviceId;
  final bool? audioFirstFallbackActive;
  final bool? micMuted;
  final bool? cameraEnabled;
  final bool? screenShareActive;

  static ParsedCallSignalPayload parse(String payloadJson) {
    final trimmed = payloadJson.trim();
    if (trimmed.isEmpty || !trimmed.startsWith('{')) {
      return const ParsedCallSignalPayload();
    }
    try {
      final decoded = jsonDecode(trimmed);
      if (decoded is! Map<Object?, Object?>) {
        return const ParsedCallSignalPayload();
      }
      final rawKind = _readString(decoded, 'media_kind') ?? _readString(decoded, 'mediaKind');
      final mediaKind = rawKind == null
          ? null
          : (rawKind.toUpperCase().contains('VIDEO') ? CallMediaKind.video : CallMediaKind.audio);
      final sdpOffer = _readString(decoded, 'sdp_offer') ?? _readString(decoded, 'sdpOffer');
      final sdpAnswer = _readString(decoded, 'sdp_answer') ?? _readString(decoded, 'sdpAnswer');
      final genericSdp = _readString(decoded, 'sdp');
      final isAnswer = _readBool(decoded, 'is_answer') ?? _readBool(decoded, 'isAnswer') ?? false;
      return ParsedCallSignalPayload(
        conversationId:
            _readString(decoded, 'conversation_id') ?? _readString(decoded, 'conversationId'),
        callerUserId:
            _readString(decoded, 'caller_user_id') ?? _readString(decoded, 'callerUserId'),
        callerDisplayName: _readString(decoded, 'caller_display_name') ??
            _readString(decoded, 'callerDisplayName'),
        mediaKind: mediaKind,
        sdp: sdpOffer ?? sdpAnswer ?? genericSdp,
        isOffer: sdpOffer != null || (genericSdp != null && !isAnswer),
        isAnswer: sdpAnswer != null || isAnswer,
        candidate: _readString(decoded, 'candidate'),
        sdpMid: _readString(decoded, 'sdp_mid') ?? _readString(decoded, 'sdpMid'),
        sdpMlineIndex: _readInt(decoded, 'sdp_mline_index') ?? _readInt(decoded, 'sdpMlineIndex'),
        reason: _readString(decoded, 'reason'),
        winningDeviceId:
            _readString(decoded, 'winning_device_id') ?? _readString(decoded, 'winningDeviceId'),
        audioFirstFallbackActive: _readBool(decoded, 'audio_first_fallback_active') ??
            _readBool(decoded, 'audioFirstFallbackActive'),
        micMuted: _readBool(decoded, 'mic_muted') ?? _readBool(decoded, 'micMuted'),
        cameraEnabled: _readBool(decoded, 'camera_enabled') ?? _readBool(decoded, 'cameraEnabled'),
        screenShareActive:
            _readBool(decoded, 'screen_share_active') ?? _readBool(decoded, 'screenShareActive'),
      );
    } on FormatException {
      return const ParsedCallSignalPayload();
    }
  }

  static String? _readString(Map<Object?, Object?> map, String key) {
    final value = map[key];
    return value is String && value.isNotEmpty ? value : null;
  }

  static bool? _readBool(Map<Object?, Object?> map, String key) {
    final value = map[key];
    return value is bool ? value : null;
  }

  static int? _readInt(Map<Object?, Object?> map, String key) {
    final value = map[key];
    if (value is int) {
      return value;
    }
    if (value is num) {
      return value.toInt();
    }
    return null;
  }
}
