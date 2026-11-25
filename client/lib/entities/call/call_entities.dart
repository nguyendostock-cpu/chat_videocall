import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';

/// UI lifecycle phases for a 1-1 P2P call screen (`US-017`..`US-020`).
enum CallUiPhase {
  idle,
  outgoingRinging,
  incomingRinging,
  connecting,
  active,
  reconnecting,
  ended,
}

/// Media kind for a 1-1 call.
enum CallMediaKind {
  audio,
  video,
}

/// Audio output route selected during an active call (`US-020`).
enum CallAudioRoute {
  earpiece,
  speaker,
  bluetooth,
}

/// Store Safety abuse report reason codes (`US-006`).
enum AbuseReasonCode {
  spam('SPAM', L10nKeys.safetyReportReasonSpam),
  harassment('HARASSMENT', L10nKeys.safetyReportReasonHarassment),
  illegalContent('ILLEGAL_CONTENT', L10nKeys.safetyReportReasonIllegal),
  impersonation('IMPERSONATION', L10nKeys.safetyReportReasonImpersonation),
  other('OTHER', L10nKeys.safetyReportReasonOther);

  const AbuseReasonCode(this.wireCode, this.l10nKey);

  final String wireCode;
  final String l10nKey;
}

/// Local media and Audio-First fallback control state for the call toolbar.
class CallMediaControlsState {
  const CallMediaControlsState({
    this.micMuted = false,
    this.cameraEnabled = false,
    this.isFrontCamera = true,
    this.audioRoute = CallAudioRoute.earpiece,
    this.screenShareActive = false,
    this.audioFirstFallbackActive = false,
  });

  final bool micMuted;
  final bool cameraEnabled;
  final bool isFrontCamera;
  final CallAudioRoute audioRoute;
  final bool screenShareActive;
  final bool audioFirstFallbackActive;

  CallMediaControlsState copyWith({
    bool? micMuted,
    bool? cameraEnabled,
    bool? isFrontCamera,
    CallAudioRoute? audioRoute,
    bool? screenShareActive,
    bool? audioFirstFallbackActive,
  }) {
    return CallMediaControlsState(
      micMuted: micMuted ?? this.micMuted,
      cameraEnabled: cameraEnabled ?? this.cameraEnabled,
      isFrontCamera: isFrontCamera ?? this.isFrontCamera,
      audioRoute: audioRoute ?? this.audioRoute,
      screenShareActive: screenShareActive ?? this.screenShareActive,
      audioFirstFallbackActive: audioFirstFallbackActive ?? this.audioFirstFallbackActive,
    );
  }
}

/// Remote peer's media state relayed via `MEDIA_STATE_UPDATE`, isolated from local controls.
class RemoteCallMediaState {
  const RemoteCallMediaState({
    this.micMuted = false,
    this.cameraEnabled = false,
    this.screenShareActive = false,
    this.audioFirstFallbackActive = false,
  });

  final bool micMuted;
  final bool cameraEnabled;
  final bool screenShareActive;
  final bool audioFirstFallbackActive;

  RemoteCallMediaState copyWith({
    bool? micMuted,
    bool? cameraEnabled,
    bool? screenShareActive,
    bool? audioFirstFallbackActive,
  }) {
    return RemoteCallMediaState(
      micMuted: micMuted ?? this.micMuted,
      cameraEnabled: cameraEnabled ?? this.cameraEnabled,
      screenShareActive: screenShareActive ?? this.screenShareActive,
      audioFirstFallbackActive: audioFirstFallbackActive ?? this.audioFirstFallbackActive,
    );
  }
}

/// Sanitized ICE server descriptor mapped for UI / WebRTC setup (Zero-PII `toString`).
class IceServerViewDto {
  const IceServerViewDto({
    required this.urls,
    this.username,
    this.credential,
  });

  factory IceServerViewDto.fromSdk(IceServerDto dto) {
    return IceServerViewDto(
      urls: dto.urls,
      username: dto.username,
      credential: dto.credential,
    );
  }

  final List<String> urls;
  final String? username;
  final String? credential;

  bool get hasCredentials =>
      username != null && username!.isNotEmpty && credential != null && credential!.isNotEmpty;

  Map<String, Object?> toWebRtcMap() {
    return <String, Object?>{
      'urls': urls,
      if (username != null) 'username': username,
      if (credential != null) 'credential': credential,
    };
  }
}

/// Complete reactive view model for the active or most recent 1-1 call.
class CallSessionView {
  const CallSessionView({
    required this.callId,
    required this.conversationId,
    required this.peerUserId,
    required this.peerDisplayName,
    required this.mediaKind,
    required this.phase,
    required this.isIncoming,
    required this.controls,
    this.remoteMedia = const RemoteCallMediaState(),
    this.startedAtMs,
    this.connectedAtMs,
    this.endedAtMs,
    this.endReason,
    this.localTextureId,
    this.remoteTextureId,
    this.iceServers = const <IceServerViewDto>[],
    this.errorMessage,
    this.peerReconnecting = false,
    this.graceTimeoutSecs,
  });

  factory CallSessionView.idle() {
    return const CallSessionView(
      callId: '',
      conversationId: '',
      peerUserId: '',
      peerDisplayName: '',
      mediaKind: CallMediaKind.audio,
      phase: CallUiPhase.idle,
      isIncoming: false,
      controls: CallMediaControlsState(),
    );
  }

  final String callId;
  final String conversationId;
  final String peerUserId;
  final String peerDisplayName;
  final CallMediaKind mediaKind;
  final CallUiPhase phase;
  final bool isIncoming;
  final CallMediaControlsState controls;
  final RemoteCallMediaState remoteMedia;
  final int? startedAtMs;
  final int? connectedAtMs;
  final int? endedAtMs;
  final String? endReason;
  final int? localTextureId;
  final int? remoteTextureId;
  final List<IceServerViewDto> iceServers;
  final String? errorMessage;
  final bool peerReconnecting;
  final int? graceTimeoutSecs;

  bool get isActiveSession => phase != CallUiPhase.idle && phase != CallUiPhase.ended;

  CallSessionView copyWith({
    String? callId,
    String? conversationId,
    String? peerUserId,
    String? peerDisplayName,
    CallMediaKind? mediaKind,
    CallUiPhase? phase,
    bool? isIncoming,
    CallMediaControlsState? controls,
    RemoteCallMediaState? remoteMedia,
    int? startedAtMs,
    int? connectedAtMs,
    int? endedAtMs,
    String? endReason,
    int? localTextureId,
    int? remoteTextureId,
    List<IceServerViewDto>? iceServers,
    String? errorMessage,
    bool clearError = false,
    bool? peerReconnecting,
    int? graceTimeoutSecs,
    bool clearGraceTimeout = false,
  }) {
    return CallSessionView(
      callId: callId ?? this.callId,
      conversationId: conversationId ?? this.conversationId,
      peerUserId: peerUserId ?? this.peerUserId,
      peerDisplayName: peerDisplayName ?? this.peerDisplayName,
      mediaKind: mediaKind ?? this.mediaKind,
      phase: phase ?? this.phase,
      isIncoming: isIncoming ?? this.isIncoming,
      controls: controls ?? this.controls,
      remoteMedia: remoteMedia ?? this.remoteMedia,
      startedAtMs: startedAtMs ?? this.startedAtMs,
      connectedAtMs: connectedAtMs ?? this.connectedAtMs,
      endedAtMs: endedAtMs ?? this.endedAtMs,
      endReason: endReason ?? this.endReason,
      localTextureId: localTextureId ?? this.localTextureId,
      remoteTextureId: remoteTextureId ?? this.remoteTextureId,
      iceServers: iceServers ?? this.iceServers,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
      peerReconnecting: peerReconnecting ?? this.peerReconnecting,
      graceTimeoutSecs: clearGraceTimeout ? null : (graceTimeoutSecs ?? this.graceTimeoutSecs),
    );
  }
}

/// Immutable prompt model for voluntarily rejoining a live SFU group call (`HRK-W5-01`).
class ActiveSfuRoomPrompt {
  const ActiveSfuRoomPrompt({
    required this.roomId,
    required this.conversationId,
    required this.roomTitle,
    required this.participantCount,
    required this.sframeRequired,
    this.isJoining = false,
  });

  final String roomId;
  final String conversationId;
  final String roomTitle;
  final int participantCount;
  final bool sframeRequired;
  final bool isJoining;

  ActiveSfuRoomPrompt copyWith({
    String? roomId,
    String? conversationId,
    String? roomTitle,
    int? participantCount,
    bool? sframeRequired,
    bool? isJoining,
  }) {
    return ActiveSfuRoomPrompt(
      roomId: roomId ?? this.roomId,
      conversationId: conversationId ?? this.conversationId,
      roomTitle: roomTitle ?? this.roomTitle,
      participantCount: participantCount ?? this.participantCount,
      sframeRequired: sframeRequired ?? this.sframeRequired,
      isJoining: isJoining ?? this.isJoining,
    );
  }
}
