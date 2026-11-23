import 'dart:developer' as developer;

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/features/call/call_signal_handler.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';

typedef OutgoingCallStartResult = ({
  String callId,
  WebRtcSessionResult session,
  List<IceServerViewDto> iceServers,
});

typedef IncomingCallAnswerResult = ({
  WebRtcSessionResult answer,
  List<IceServerViewDto> iceServers,
});

/// Stateless call operations supporting `CallController` offer/answer, token sync, and signaling.
class CallSessionActions {
  const CallSessionActions({
    required this.callSdk,
    required this.webRtc,
    required this.callKit,
    required this.coordinator,
  });

  final ChatCallSdk callSdk;
  final WebRtcMediaBridge webRtc;
  final CallKitBridge callKit;
  final CallSignalCoordinator coordinator;

  Future<List<IceServerViewDto>> loadIceServers() async {
    final config = await callSdk.getIceServers();
    return config.iceServers.map(IceServerViewDto.fromSdk).toList();
  }

  Future<OutgoingCallStartResult?> startOutgoingSession({
    required String conversationId,
    required String peerDisplayName,
    required bool videoEnabled,
    required bool Function() isMounted,
  }) async {
    final iceServers = await loadIceServers();
    if (!isMounted()) return null;

    final provisionalId = 'outgoing-${DateTime.now().millisecondsSinceEpoch}';
    final session = await webRtc.createOffer(
      callId: provisionalId,
      videoEnabled: videoEnabled,
      iceServers: iceServers.map((s) => s.toWebRtcMap()).toList(),
    );
    final callId = await callSdk.callStart1to1(
      conversationId: conversationId,
      mediaKind: videoEnabled ? CallMediaKindDto.video : CallMediaKindDto.audio,
      sdpOffer: session.sdp,
    );
    if (!isMounted()) return null;

    await webRtc.rebindSession(fromCallId: provisionalId, toCallId: callId);
    if (!isMounted()) return null;

    await coordinator.notifyOutgoingBridges(
      callId: callId,
      calleeName: peerDisplayName,
      hasVideo: videoEnabled,
    );
    if (!isMounted()) return null;

    return (callId: callId, session: session, iceServers: iceServers);
  }

  Future<IncomingCallAnswerResult?> acceptIncomingSession({
    required String callId,
    required String remoteSdpOffer,
    required bool withVideo,
    required List<IceServerViewDto> existingIceServers,
    required bool Function() isMounted,
  }) async {
    final iceServers = existingIceServers.isNotEmpty ? existingIceServers : await loadIceServers();
    final answer = await webRtc.createAnswer(
      callId: callId,
      remoteSdpOffer: remoteSdpOffer,
      videoEnabled: withVideo,
      iceServers: iceServers.map((s) => s.toWebRtcMap()).toList(),
    );
    await callSdk.callAnswer(callId: callId, sdpAnswer: answer.sdp);
    await coordinator.notifyCallAccepted(callId: callId, hasVideo: withVideo);
    if (!isMounted()) return null;
    await callKit.reportCallConnected(callId: callId);
    if (!isMounted()) return null;
    return (answer: answer, iceServers: iceServers);
  }

  Future<void> syncCachedVoipToken({required bool Function() isMounted}) async {
    try {
      final token = await callKit.getVoipPushToken();
      if (!isMounted() || token == null || token.isEmpty) return;
      await callSdk.updatePushTokens(voipPushToken: token);
    } on Object catch (error, stackTrace) {
      developer.log(
        'CallController failed to sync cached VoIP push token.',
        name: 'chat_client.call_controller',
        error: error,
        stackTrace: stackTrace,
      );
    }
  }

  Future<void> syncMediaState({
    required String callId,
    required CallMediaControlsState controls,
  }) async {
    try {
      await callSdk.callUpdateMediaState(
        callId: callId,
        state: CallMediaStateDto(
          micMuted: controls.micMuted,
          cameraEnabled: controls.cameraEnabled,
          screenShareActive: controls.screenShareActive,
          audioFirstFallbackActive: controls.audioFirstFallbackActive,
        ),
      );
    } on Object {
      // Best-effort signaling sync; local track state remains updated.
    }
  }

  Future<void> triggerIceRestart({
    required String callId,
    required bool Function() isMounted,
  }) async {
    final sdp = await webRtc.createIceRestartOffer(callId: callId);
    if (sdp == null || !isMounted()) return;
    await callSdk.callSendIceRestart(callId: callId, sdp: sdp, isAnswer: false);
  }

  static CallAudioRoute nextAudioRoute(CallAudioRoute current) {
    return switch (current) {
      CallAudioRoute.earpiece => CallAudioRoute.speaker,
      CallAudioRoute.speaker => CallAudioRoute.bluetooth,
      CallAudioRoute.bluetooth => CallAudioRoute.earpiece,
    };
  }
}
