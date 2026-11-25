import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/call_notification_prefs.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_os_event_router.dart';
import 'package:chat_client/features/call/call_recovery_coordinator.dart';
import 'package:chat_client/features/call/call_session_actions.dart';
import 'package:chat_client/features/call/call_signal_handler.dart';
import 'package:chat_client/features/call/pending_call_navigation_provider.dart';
import 'package:chat_client/features/call/pending_chat_navigation_provider.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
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

  CallSessionActions get _actions => CallSessionActions(
        callSdk: ref.read(chatCallSdkProvider),
        webRtc: ref.read(webRtcMediaBridgeProvider),
        callKit: ref.read(callKitBridgeProvider),
        coordinator: _coordinator,
      );

  CallRecoveryCoordinator get _recoveryCoordinator => CallRecoveryCoordinator(
        callSdk: ref.read(chatCallSdkProvider),
        webRtc: ref.read(webRtcMediaBridgeProvider),
        callKit: ref.read(callKitBridgeProvider),
        androidCall: ref.read(androidCallBridgeProvider),
        readState: () => state,
        writeState: (next) => state = next,
        isMounted: () => ref.mounted,
        readConversations: () => ref.exists(conversationListProvider)
            ? ref.read(conversationListProvider).asData?.value
            : null,
        onTriggerIceRestart: triggerIceRestart,
      );

  CallOsEventRouter get _osEventRouter => CallOsEventRouter(
        readState: () => state,
        callSdk: ref.read(chatCallSdkProvider),
        onAcceptIncoming: acceptIncomingCall,
        onDeclineIncoming: declineIncomingCall,
        onHangup: hangup,
        onToggleMic: toggleMic,
        onSetAudioRoute: setAudioRoute,
        onIncomingPush: receiveIncomingPush,
        onActivateConversation: _activateConversation,
        onOpenActiveCall: _openActiveCall,
      );

  @override
  CallSessionView build() {
    final callSub = ref
        .watch(chatCallSdkProvider)
        .watchCallEvents()
        .listen((event) => unawaited(handleSignalEvent(event)));
    final kitSub = ref
        .watch(callKitBridgeProvider)
        .actions
        .listen((action) => unawaited(_osEventRouter.handleCallKitAction(action)));
    final androidSub = ref
        .watch(androidCallBridgeProvider)
        .events
        .listen((event) => unawaited(_osEventRouter.handleAndroidCallEvent(event)));
    final desktopSub = ref
        .watch(desktopNotificationBridgeProvider)
        .events
        .listen((event) => unawaited(_osEventRouter.handleDesktopNotificationEvent(event)));
    ref.listen<AuthSessionDto?>(authSessionProvider, (prev, next) {
      if (prev == null && next != null) {
        unawaited(_actions.syncCachedVoipToken(isMounted: () => ref.mounted));
      }
    });
    if (ref.read(authSessionProvider) != null) {
      unawaited(_actions.syncCachedVoipToken(isMounted: () => ref.mounted));
    }
    ref.onDispose(() {
      unawaited(callSub.cancel());
      unawaited(kitSub.cancel());
      unawaited(androidSub.cancel());
      unawaited(desktopSub.cancel());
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
      final started = await _actions.startOutgoingSession(
        conversationId: conversationId,
        peerUserId: peerUserId,
        peerDisplayName: peerDisplayName,
        mediaKind: mediaKind,
        isMounted: () => ref.mounted,
      );
      if (started == null || !ref.mounted) return null;
      state = started;
      return started.callId;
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
    bool notifyCallKitIncoming = true,
    bool notifyAndroidIncoming = true,
  }) async {
    try {
      final resolvedCallerName = _recoveryCoordinator.resolvePeerDisplayName(
        rawName: callerDisplayName,
        conversationId: conversationId,
      );
      final incomingView = await _actions.registerIncomingPush(
        callId: callId,
        conversationId: conversationId,
        callerUserId: callerUserId,
        callerDisplayName: resolvedCallerName,
        mediaKind: mediaKind,
        createdAtMs: createdAtMs,
        sdpOffer: sdpOffer,
        isMounted: () => ref.mounted,
      );
      if (incomingView == null) return;
      _pendingRemoteOfferSdp = sdpOffer;
      state = incomingView;
      await _coordinator.notifyIncomingBridges(
        callId: callId,
        conversationId: conversationId,
        callerDisplayName: resolvedCallerName,
        hasVideo: mediaKind == CallMediaKind.video,
        activeConversationId: ref.read(activeConversationIdProvider),
        isAppForeground: ref.read(appIsForegroundProvider),
        isDndEnabled: ref.read(dndEnabledProvider),
        createdAtMs: createdAtMs,
        notifyCallKitIncoming: notifyCallKitIncoming,
        notifyAndroidIncoming: notifyAndroidIncoming,
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<void> acceptIncomingCall({required bool withVideo}) async {
    if (state.callId.isEmpty) return;
    try {
      final accepted = await _actions.acceptIncomingSession(
        callId: state.callId,
        remoteSdpOffer: _pendingRemoteOfferSdp ?? '',
        withVideo: withVideo,
        existingIceServers: state.iceServers,
        isMounted: () => ref.mounted,
        callerName: state.peerDisplayName,
      );
      if (accepted == null || !ref.mounted) return;
      state = state.copyWith(
        phase: CallUiPhase.active,
        connectedAtMs: state.connectedAtMs ?? DateTime.now().millisecondsSinceEpoch,
        localTextureId: accepted.answer.localTextureId,
        remoteTextureId: accepted.answer.remoteTextureId,
        iceServers: accepted.iceServers,
        controls: state.controls.copyWith(cameraEnabled: withVideo),
        peerReconnecting: false,
        clearGraceTimeout: true,
        clearError: true,
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<void> declineIncomingCall({String reason = 'DECLINED'}) =>
      _terminateCall(reject: true, reason: reason);

  Future<void> hangup({String reason = 'NORMAL'}) => _terminateCall(reject: false, reason: reason);

  Future<void> _terminateCall({required bool reject, required String reason}) async {
    if (state.callId.isEmpty) return;
    final activeCallId = state.callId;
    try {
      final sdk = ref.read(chatCallSdkProvider);
      if (reject) {
        await sdk.callReject(callId: activeCallId, reason: reason);
      } else {
        await sdk.callHangup(callId: activeCallId, reason: reason);
      }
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
    await _coordinator.setMicMuted(callId: state.callId, muted: nextMuted);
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
    await _coordinator.setAudioRoute(callId: state.callId, route: route.name);
    if (!ref.mounted) return;
    state = state.copyWith(controls: state.controls.copyWith(audioRoute: route));
  }

  Future<void> cycleAudioRoute() =>
      setAudioRoute(CallSessionActions.nextAudioRoute(state.controls.audioRoute));

  Future<void> triggerIceRestart() async {
    if (!state.isActiveSession) return;
    state = state.copyWith(phase: CallUiPhase.reconnecting);
    await _actions.triggerIceRestart(callId: state.callId, isMounted: () => ref.mounted);
  }

  void dismissEndedCall() {
    if (!ref.mounted) return;
    _pendingRemoteOfferSdp = null;
    state = CallSessionView.idle();
  }

  /// Synchronizes 1-1 P2P screen-share state without affecting SFU rooms.
  Future<void> setScreenShareActive(bool active) async {
    if (!state.isActiveSession || state.controls.screenShareActive == active) return;
    await _syncControls(state.controls.copyWith(screenShareActive: active));
  }

  /// Releases legacy 1-1 P2P state and native textures after Make-Before-Break SFU `MEDIA_READY`
  /// without emitting `CallHangup` that would disrupt the upgraded SFU room (`BLK-G3-P3-03`).
  Future<void> releaseAfterSfuCutover({String? p2pCallId}) async {
    if (state.phase == CallUiPhase.idle) return;
    if (p2pCallId != null && p2pCallId.isNotEmpty && state.callId != p2pCallId) return;
    final textures = <int>[
      if (state.localTextureId != null) state.localTextureId!,
      if (state.remoteTextureId != null) state.remoteTextureId!,
    ];
    final legacyCallId = state.callId;
    _pendingRemoteOfferSdp = null;
    state = CallSessionView.idle();
    await _coordinator.releaseCutoverMedia(legacyCallId: legacyCallId, textures: textures);
  }

  Future<void> handleSignalEvent(CallSignalEventDto event) async {
    if (await _recoveryCoordinator.tryHandleSignal(event)) {
      return;
    }
    final enrichedEvent = _recoveryCoordinator.enrichIncomingSignalEvent(event);
    final result = await _coordinator.applySignal(
      current: state,
      event: enrichedEvent,
      activeConversationId: ref.read(activeConversationIdProvider),
      isAppForeground: ref.read(appIsForegroundProvider),
      isDndEnabled: ref.read(dndEnabledProvider),
      localDeviceId: ref.read(authSessionProvider)?.deviceId,
    );
    if (!ref.mounted) return;
    if (result.pendingOfferSdp != null) {
      _pendingRemoteOfferSdp = result.pendingOfferSdp;
    } else if (result.ended) {
      _pendingRemoteOfferSdp = null;
    }
    if (result.nextState != null) state = result.nextState!;
  }

  void _activateConversation(String conversationId) {
    if (!ref.mounted) return;
    ref.read(activeConversationIdProvider.notifier).setActive(conversationId);
    ref.read(pendingChatNavigationProvider.notifier).requestNavigation(conversationId);
  }

  void _openActiveCall({required String callId, required bool isGroup}) {
    if (!ref.mounted) return;
    ref.read(pendingCallNavigationProvider.notifier).requestNavigation(
          callId: callId,
          isGroup: isGroup,
        );
  }

  Future<void> _syncControls(CallMediaControlsState nextControls) async {
    if (!ref.mounted) return;
    state = state.copyWith(controls: nextControls);
    await _actions.syncMediaState(callId: state.callId, controls: nextControls);
  }

  Future<void> _endLocalSession({required String callId, required String reason}) async {
    _pendingRemoteOfferSdp = null;
    await _coordinator.cleanupSession(callId: callId, reason: reason);
    if (!ref.mounted) return;
    state = state.copyWith(
      phase: CallUiPhase.ended,
      endedAtMs: DateTime.now().millisecondsSinceEpoch,
      endReason: reason,
      peerReconnecting: false,
      clearGraceTimeout: true,
    );
  }
}
