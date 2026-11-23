import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/call_notification_prefs.dart';
import 'package:chat_client/features/call/call_signal_handler.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Reactive controller managing 1-1 Audio/Video Call UI state, WebRTC textures, and OS bridges.
final callControllerProvider = NotifierProvider<CallController, CallSessionView>(
  CallController.new,
);

class CallController extends Notifier<CallSessionView> {
  String? _pendingRemoteOfferSdp;

  CallSignalCoordinator get _coordinator => CallSignalCoordinator(
        webRtc: ref.read(webRtcMediaBridgeProvider),
        callKit: ref.read(callKitBridgeProvider),
        androidCall: ref.read(androidCallBridgeProvider),
        desktopNotify: ref.read(desktopNotificationBridgeProvider),
      );

  @override
  CallSessionView build() {
    final callSub = ref.watch(chatCallSdkProvider).watchCallEvents().listen(
          (event) => unawaited(handleSignalEvent(event)),
        );
    final kitSub = ref.watch(callKitBridgeProvider).actions.listen(
          (action) => unawaited(_handleCallKitAction(action)),
        );
    ref.onDispose(() {
      unawaited(callSub.cancel());
      unawaited(kitSub.cancel());
    });
    return CallSessionView.idle();
  }

  Future<String?> startOutgoingCall({
    required String conversationId,
    required String peerUserId,
    required String peerDisplayName,
    required CallMediaKind mediaKind,
  }) async {
    try {
      final callSdk = ref.read(chatCallSdkProvider);
      final webRtc = ref.read(webRtcMediaBridgeProvider);
      final iceServers = await _loadIceServers(callSdk);
      if (!ref.mounted) return null;

      final provisionalId = 'outgoing-${DateTime.now().millisecondsSinceEpoch}';
      final videoEnabled = mediaKind == CallMediaKind.video;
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
      if (!ref.mounted) return null;

      await ref.read(callKitBridgeProvider).reportOutgoingCall(
            callId: callId,
            calleeName: peerDisplayName,
            hasVideo: videoEnabled,
          );
      await ref.read(androidCallBridgeProvider).startCallForegroundService(
            callId: callId,
            hasVideo: videoEnabled,
          );
      if (!ref.mounted) return null;

      state = CallSessionView(
        callId: callId,
        conversationId: conversationId,
        peerUserId: peerUserId,
        peerDisplayName: peerDisplayName,
        mediaKind: mediaKind,
        phase: CallUiPhase.outgoingRinging,
        isIncoming: false,
        startedAtMs: DateTime.now().millisecondsSinceEpoch,
        localTextureId: session.localTextureId,
        remoteTextureId: session.remoteTextureId,
        iceServers: iceServers,
        controls: CallMediaControlsState(cameraEnabled: videoEnabled),
      );
      return callId;
    } on Object catch (error) {
      if (!ref.mounted) return null;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
      return null;
    }
  }

  Future<void> receiveIncomingPush({
    required String callId,
    required String conversationId,
    required String callerUserId,
    required String callerDisplayName,
    required CallMediaKind mediaKind,
    required int createdAtMs,
    String? sdpOffer,
  }) async {
    try {
      await ref.read(chatCallSdkProvider).handleIncomingCallPush(
            callId: callId,
            conversationId: conversationId,
            callerUserId: callerUserId,
            callerDisplayName: callerDisplayName,
            mediaKind: mediaKind == CallMediaKind.video
                ? CallMediaKindDto.video
                : CallMediaKindDto.audio,
            createdAtMs: createdAtMs,
            sdpOffer: sdpOffer,
          );
      if (!ref.mounted) return;
      _pendingRemoteOfferSdp = sdpOffer;
      state = CallSessionView(
        callId: callId,
        conversationId: conversationId,
        peerUserId: callerUserId,
        peerDisplayName: callerDisplayName,
        mediaKind: mediaKind,
        phase: CallUiPhase.incomingRinging,
        isIncoming: true,
        startedAtMs: DateTime.now().millisecondsSinceEpoch,
        controls: CallMediaControlsState(cameraEnabled: mediaKind == CallMediaKind.video),
      );
      await _coordinator.notifyIncomingBridges(
        callId: callId,
        conversationId: conversationId,
        callerDisplayName: callerDisplayName,
        hasVideo: mediaKind == CallMediaKind.video,
        activeConversationId: ref.read(activeConversationIdProvider),
        isAppForeground: ref.read(appIsForegroundProvider),
        isDndEnabled: ref.read(dndEnabledProvider),
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<void> acceptIncomingCall({required bool withVideo}) async {
    if (state.callId.isEmpty) return;
    try {
      final callSdk = ref.read(chatCallSdkProvider);
      final webRtc = ref.read(webRtcMediaBridgeProvider);
      final iceServers =
          state.iceServers.isNotEmpty ? state.iceServers : await _loadIceServers(callSdk);
      final answer = await webRtc.createAnswer(
        callId: state.callId,
        remoteSdpOffer: _pendingRemoteOfferSdp ?? '',
        videoEnabled: withVideo,
        iceServers: iceServers.map((s) => s.toWebRtcMap()).toList(),
      );
      await callSdk.callAnswer(callId: state.callId, sdpAnswer: answer.sdp);
      await ref.read(androidCallBridgeProvider).startCallForegroundService(
            callId: state.callId,
            hasVideo: withVideo,
          );
      if (!ref.mounted) return;
      state = state.copyWith(
        phase: CallUiPhase.connecting,
        localTextureId: answer.localTextureId,
        remoteTextureId: answer.remoteTextureId,
        iceServers: iceServers,
        controls: state.controls.copyWith(cameraEnabled: withVideo),
        clearError: true,
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<void> declineIncomingCall({String reason = 'DECLINED'}) async {
    if (state.callId.isEmpty) return;
    final activeCallId = state.callId;
    try {
      await ref.read(chatCallSdkProvider).callReject(callId: activeCallId, reason: reason);
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    } finally {
      await _endLocalSession(callId: activeCallId, reason: reason);
    }
  }

  Future<void> hangup({String reason = 'NORMAL'}) async {
    if (state.callId.isEmpty) return;
    final activeCallId = state.callId;
    try {
      await ref.read(chatCallSdkProvider).callHangup(callId: activeCallId, reason: reason);
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    } finally {
      await _endLocalSession(callId: activeCallId, reason: reason);
    }
  }

  Future<void> toggleMic() async {
    if (!state.isActiveSession) return;
    final nextMuted = !state.controls.micMuted;
    await ref.read(webRtcMediaBridgeProvider).setMicMuted(callId: state.callId, muted: nextMuted);
    await _syncControls(state.controls.copyWith(micMuted: nextMuted));
  }

  Future<void> toggleCamera() async {
    if (!state.isActiveSession) return;
    final nextEnabled = !state.controls.cameraEnabled;
    await ref
        .read(webRtcMediaBridgeProvider)
        .setCameraEnabled(callId: state.callId, enabled: nextEnabled);
    await _syncControls(state.controls.copyWith(cameraEnabled: nextEnabled));
  }

  Future<void> flipCamera() async {
    if (!state.isActiveSession) return;
    await ref.read(webRtcMediaBridgeProvider).switchCamera(callId: state.callId);
    if (!ref.mounted) return;
    state = state.copyWith(
      controls: state.controls.copyWith(isFrontCamera: !state.controls.isFrontCamera),
    );
  }

  Future<void> setAudioRoute(CallAudioRoute route) async {
    if (!state.isActiveSession) return;
    await ref
        .read(webRtcMediaBridgeProvider)
        .setAudioRoute(callId: state.callId, route: route.name);
    await ref.read(callKitBridgeProvider).setAudioRoute(callId: state.callId, route: route.name);
    if (!ref.mounted) return;
    state = state.copyWith(controls: state.controls.copyWith(audioRoute: route));
  }

  Future<void> cycleAudioRoute() {
    final next = switch (state.controls.audioRoute) {
      CallAudioRoute.earpiece => CallAudioRoute.speaker,
      CallAudioRoute.speaker => CallAudioRoute.bluetooth,
      CallAudioRoute.bluetooth => CallAudioRoute.earpiece,
    };
    return setAudioRoute(next);
  }

  Future<void> triggerIceRestart() async {
    if (!state.isActiveSession) return;
    state = state.copyWith(phase: CallUiPhase.reconnecting);
    final sdp =
        await ref.read(webRtcMediaBridgeProvider).createIceRestartOffer(callId: state.callId);
    if (sdp == null || !ref.mounted) return;
    await ref.read(chatCallSdkProvider).callSendIceRestart(
          callId: state.callId,
          sdp: sdp,
          isAnswer: false,
        );
  }

  void dismissEndedCall() {
    _pendingRemoteOfferSdp = null;
    state = CallSessionView.idle();
  }

  Future<void> handleSignalEvent(CallSignalEventDto event) async {
    final result = await _coordinator.applySignal(
      current: state,
      event: event,
      activeConversationId: ref.read(activeConversationIdProvider),
      isAppForeground: ref.read(appIsForegroundProvider),
      isDndEnabled: ref.read(dndEnabledProvider),
    );
    if (!ref.mounted) return;
    if (result.pendingOfferSdp != null) {
      _pendingRemoteOfferSdp = result.pendingOfferSdp;
    } else if (result.ended) {
      _pendingRemoteOfferSdp = null;
    }
    if (result.nextState != null) {
      state = result.nextState!;
    }
  }

  Future<void> _handleCallKitAction(CallKitActionEvent action) async {
    if (action.callId != state.callId) return;
    switch (action.kind) {
      case CallKitActionKind.answer:
        await acceptIncomingCall(withVideo: state.mediaKind == CallMediaKind.video);
      case CallKitActionKind.decline:
        await declineIncomingCall();
      case CallKitActionKind.end:
        await hangup();
      case CallKitActionKind.muteToggled:
        if (action.muted != null && action.muted != state.controls.micMuted) {
          await toggleMic();
        }
      case CallKitActionKind.audioRouteChanged:
        final route = CallAudioRoute.values.where((r) => r.name == action.audioRoute).firstOrNull;
        if (route != null) {
          await setAudioRoute(route);
        }
    }
  }

  Future<void> _syncControls(CallMediaControlsState nextControls) async {
    if (!ref.mounted) return;
    state = state.copyWith(controls: nextControls);
    try {
      await ref.read(chatCallSdkProvider).callUpdateMediaState(
            callId: state.callId,
            state: CallMediaStateDto(
              micMuted: nextControls.micMuted,
              cameraEnabled: nextControls.cameraEnabled,
              screenShareActive: nextControls.screenShareActive,
              audioFirstFallbackActive: nextControls.audioFirstFallbackActive,
            ),
          );
    } on Object {
      // Best-effort signaling sync; local track state remains updated.
    }
  }

  Future<List<IceServerViewDto>> _loadIceServers(ChatCallSdk callSdk) async {
    final config = await callSdk.getIceServers();
    return config.iceServers.map(IceServerViewDto.fromSdk).toList();
  }

  Future<void> _endLocalSession({required String callId, required String reason}) async {
    _pendingRemoteOfferSdp = null;
    await _coordinator.cleanupSession(callId: callId, reason: reason);
    if (!ref.mounted) return;
    state = state.copyWith(
      phase: CallUiPhase.ended,
      endedAtMs: DateTime.now().millisecondsSinceEpoch,
      endReason: reason,
    );
  }
}
