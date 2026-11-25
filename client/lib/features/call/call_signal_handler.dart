import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/features/call/call_signal_parser.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';

/// Stateless helper coordinating WebRTC/OS bridges and signaling transitions for [CallController].
class CallSignalCoordinator {
  const CallSignalCoordinator({
    required this.webRtc,
    required this.callKit,
    required this.androidCall,
    required this.desktopNotify,
  });

  final WebRtcMediaBridge webRtc;
  final CallKitBridge callKit;
  final AndroidCallBridge androidCall;
  final DesktopNotificationBridge desktopNotify;

  Future<void> notifyOutgoingBridges({
    required String callId,
    required String calleeName,
    required bool hasVideo,
  }) async {
    await callKit.reportOutgoingCall(
      callId: callId,
      calleeName: calleeName,
      hasVideo: hasVideo,
    );
    await androidCall.registerTelecomConnection(
      callId: callId,
      callerName: calleeName,
      isOutgoing: true,
    );
    await androidCall.startCallForegroundService(
      callId: callId,
      hasVideo: hasVideo,
      callerName: calleeName,
    );
  }

  Future<void> notifyCallAccepted({
    required String callId,
    required bool hasVideo,
    String? callerName,
  }) async {
    await androidCall.dismissIncomingCallNotification(callId: callId);
    await androidCall.startCallForegroundService(
      callId: callId,
      hasVideo: hasVideo,
      callerName: callerName,
    );
  }

  Future<void> setMicMuted({
    required String callId,
    required bool muted,
  }) async {
    await webRtc.setMicMuted(callId: callId, muted: muted);
    await callKit.setMuted(callId: callId, muted: muted);
  }

  Future<void> setAudioRoute({
    required String callId,
    required String route,
  }) async {
    await webRtc.setAudioRoute(callId: callId, route: route);
    await callKit.setAudioRoute(callId: callId, route: route);
  }

  Future<void> notifyIncomingBridges({
    required String callId,
    required String conversationId,
    required String callerDisplayName,
    required bool hasVideo,
    required String? activeConversationId,
    required bool isAppForeground,
    required bool isDndEnabled,
    int? createdAtMs,
    bool notifyCallKitIncoming = true,
    bool notifyAndroidIncoming = true,
  }) async {
    if (notifyCallKitIncoming) {
      await callKit.reportIncomingCall(
        callId: callId,
        callerName: callerDisplayName,
        hasVideo: hasVideo,
      );
    }
    await androidCall.registerTelecomConnection(
      callId: callId,
      callerName: callerDisplayName,
      isOutgoing: false,
    );
    if (notifyAndroidIncoming && !isDndEnabled) {
      await androidCall.showIncomingCallNotification(
        callId: callId,
        conversationId: conversationId,
        callerName: callerDisplayName,
        hasVideo: hasVideo,
        createdAtMs: createdAtMs,
      );
    }
    await desktopNotify.notifyIncomingCall(
      callId: callId,
      conversationId: conversationId,
      callerName: callerDisplayName,
      hasVideo: hasVideo,
      activeConversationId: activeConversationId,
      isAppForeground: isAppForeground,
      isDndEnabled: isDndEnabled,
    );
  }

  Future<void> cleanupSession({
    required String callId,
    required String reason,
  }) async {
    await webRtc.disposeSession(callId: callId);
    await callKit.endCall(callId: callId, reason: reason);
    await androidCall.dismissIncomingCallNotification(callId: callId);
    await androidCall.endTelecomConnection(callId: callId, reason: reason);
    await androidCall.stopCallForegroundService(callId: callId);
  }

  Future<void> releaseCutoverMedia({
    required String legacyCallId,
    required List<int> textures,
  }) async {
    if (textures.isNotEmpty) {
      await webRtc.disposeRendererTextures(textures);
    }
    if (legacyCallId.isNotEmpty) {
      await webRtc.disposeSession(callId: legacyCallId);
    }
  }

  /// Applies an incoming signaling event to [current], returning updated state or `null` if ignored.
  Future<({CallSessionView? nextState, String? pendingOfferSdp, bool ended})> applySignal({
    required CallSessionView current,
    required CallSignalEventDto event,
    required String? activeConversationId,
    required bool isAppForeground,
    required bool isDndEnabled,
    String? localDeviceId,
  }) async {
    final parsed = ParsedCallSignalPayload.parse(event.payloadJson);
    final kind = event.eventType.trim().toUpperCase();

    switch (kind) {
      case 'INCOMING_INVITE':
      case 'INVITE':
        if (current.callId == event.callId && current.isActiveSession) {
          return (
            nextState: current.copyWith(
              conversationId: parsed.conversationId ?? current.conversationId,
              peerUserId: parsed.callerUserId ?? current.peerUserId,
              peerDisplayName: parsed.callerDisplayName ?? current.peerDisplayName,
            ),
            pendingOfferSdp: parsed.sdp,
            ended: false,
          );
        }
        final mediaKind = parsed.mediaKind ?? CallMediaKind.audio;
        final callerName = parsed.callerDisplayName ?? 'Người dùng';
        await notifyIncomingBridges(
          callId: event.callId,
          conversationId: parsed.conversationId ?? '',
          callerDisplayName: callerName,
          hasVideo: mediaKind == CallMediaKind.video,
          activeConversationId: activeConversationId,
          isAppForeground: isAppForeground,
          isDndEnabled: isDndEnabled,
        );
        return (
          nextState: CallSessionView(
            callId: event.callId,
            conversationId: parsed.conversationId ?? current.conversationId,
            peerUserId: parsed.callerUserId ?? 'peer',
            peerDisplayName: callerName,
            mediaKind: mediaKind,
            phase: CallUiPhase.incomingRinging,
            isIncoming: true,
            startedAtMs: DateTime.now().millisecondsSinceEpoch,
            controls: CallMediaControlsState(cameraEnabled: mediaKind == CallMediaKind.video),
            remoteMedia: RemoteCallMediaState(cameraEnabled: mediaKind == CallMediaKind.video),
          ),
          pendingOfferSdp: parsed.sdp,
          ended: false,
        );
      case 'RINGING':
        if (current.callId != event.callId) return _noop();
        return _update(current.copyWith(phase: CallUiPhase.outgoingRinging));
      case 'ANSWER':
        if (current.callId != event.callId) return _noop();
        if (parsed.sdp != null) {
          await webRtc.setRemoteDescription(
            callId: event.callId,
            sdp: parsed.sdp!,
            isOffer: false,
          );
        }
        await callKit.reportCallConnected(callId: event.callId);
        return _update(
          current.copyWith(
            phase: CallUiPhase.active,
            connectedAtMs: current.connectedAtMs ?? DateTime.now().millisecondsSinceEpoch,
            peerReconnecting: false,
            clearGraceTimeout: true,
          ),
        );
      case 'CONNECTED':
      case 'MEDIA_CONNECTED':
        if (current.callId != event.callId) return _noop();
        await callKit.reportCallConnected(callId: event.callId);
        return _update(
          current.copyWith(
            phase: CallUiPhase.active,
            connectedAtMs: current.connectedAtMs ?? DateTime.now().millisecondsSinceEpoch,
            peerReconnecting: false,
            clearGraceTimeout: true,
          ),
        );
      case 'PEER_RECONNECTING':
        if (current.callId != event.callId || !current.isActiveSession) return _noop();
        return _update(
          current.copyWith(
            phase: CallUiPhase.reconnecting,
            peerReconnecting: true,
            graceTimeoutSecs: parsed.graceTimeoutSecs,
          ),
        );
      case 'RECONNECTING':
        if (current.callId != event.callId) return _noop();
        return _update(current.copyWith(phase: CallUiPhase.reconnecting));
      case 'ICE_RESTART':
        if (current.callId != event.callId) return _noop();
        if (parsed.sdp != null) {
          await webRtc.setRemoteDescription(
            callId: event.callId,
            sdp: parsed.sdp!,
            isOffer: !parsed.isAnswer,
          );
        }
        if (parsed.isAnswer) {
          await callKit.reportCallConnected(callId: event.callId);
          return _update(
            current.copyWith(
              phase: CallUiPhase.active,
              connectedAtMs: current.connectedAtMs ?? DateTime.now().millisecondsSinceEpoch,
              peerReconnecting: false,
              clearGraceTimeout: true,
            ),
          );
        }
        return _update(current.copyWith(phase: CallUiPhase.reconnecting));
      case 'ICE_CANDIDATE':
        if (current.callId == event.callId && parsed.candidate != null) {
          await webRtc.addIceCandidate(
            callId: event.callId,
            candidate: parsed.candidate!,
            sdpMid: parsed.sdpMid ?? '0',
            sdpMlineIndex: parsed.sdpMlineIndex ?? 0,
          );
        }
        return _noop();
      case 'MEDIA_STATE_UPDATE':
        if (current.callId != event.callId) return _noop();
        return _update(
          current.copyWith(
            remoteMedia: current.remoteMedia.copyWith(
              micMuted: parsed.micMuted,
              cameraEnabled: parsed.cameraEnabled,
              screenShareActive: parsed.screenShareActive,
              audioFirstFallbackActive: parsed.audioFirstFallbackActive,
            ),
          ),
        );
      case 'AUDIO_FIRST_FALLBACK':
        if (current.callId != event.callId) return _noop();
        return _update(
          current.copyWith(
            controls: current.controls.copyWith(
              audioFirstFallbackActive: parsed.audioFirstFallbackActive ?? true,
            ),
          ),
        );
      case 'ANSWERED_ELSEWHERE':
        if (current.callId != event.callId) return _noop();
        if (localDeviceId != null &&
            localDeviceId.isNotEmpty &&
            parsed.winningDeviceId != null &&
            parsed.winningDeviceId == localDeviceId) {
          return _noop();
        }
        return _endRemoteCall(
          current: current,
          callId: event.callId,
          reason: parsed.reason ?? kind,
        );
      case 'REJECT':
      case 'CANCEL':
      case 'HANGUP':
      case 'BUSY':
      case 'TIMEOUT':
        if (current.callId != event.callId) return _noop();
        return _endRemoteCall(
          current: current,
          callId: event.callId,
          reason: parsed.reason ?? kind,
        );
      default:
        return _noop();
    }
  }

  Future<({CallSessionView? nextState, String? pendingOfferSdp, bool ended})> _endRemoteCall({
    required CallSessionView current,
    required String callId,
    required String reason,
  }) async {
    await cleanupSession(callId: callId, reason: reason);
    return (
      nextState: current.copyWith(
        phase: CallUiPhase.ended,
        endedAtMs: DateTime.now().millisecondsSinceEpoch,
        endReason: reason,
      ),
      pendingOfferSdp: null,
      ended: true,
    );
  }

  ({CallSessionView? nextState, String? pendingOfferSdp, bool ended}) _noop() {
    return (nextState: null, pendingOfferSdp: null, ended: false);
  }

  ({CallSessionView? nextState, String? pendingOfferSdp, bool ended}) _update(
    CallSessionView view,
  ) {
    return (nextState: view, pendingOfferSdp: null, ended: false);
  }
}
