/// Event kinds emitted over `chat.videocall/android_call_events` (`US-022`).
enum AndroidCallEventKind {
  callAccepted,
  callDeclined,
  callEnded,
  telecomDisconnected,
  incomingPush,
  incomingUiOpened,
  activeCallOpened,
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
    this.isGroup,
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
  final bool? isGroup;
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

/// Parses an untyped Android EventChannel payload into a strongly typed [AndroidCallEvent].
AndroidCallEvent? parseAndroidCallEvent(Object? rawEvent) {
  if (rawEvent is! Map<Object?, Object?>) return null;
  final type = _readString(rawEvent, 'type');
  final callId = _readString(rawEvent, 'callId');
  if (type == null || callId == null) return null;

  return switch (type) {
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
    'active_call_opened' => AndroidCallEvent(
        kind: AndroidCallEventKind.activeCallOpened,
        callId: callId,
        isGroup: _readBool(rawEvent, 'isGroup') ?? false,
      ),
    'telecom_audio_state' => AndroidCallEvent(
        kind: AndroidCallEventKind.telecomAudioState,
        callId: callId,
        muted: _readBool(rawEvent, 'muted'),
        audioRoute: _parseAudioRoute(rawEvent['route']),
      ),
    _ => null,
  };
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
