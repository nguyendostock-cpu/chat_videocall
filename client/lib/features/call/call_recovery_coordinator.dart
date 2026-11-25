import 'dart:convert';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/features/call/call_signal_parser.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';

/// Coordinates cold-start P2P call recovery, `PEER_RECONNECTING`, and 2-way `ICE_RESTART`
/// extracted from [CallController] to stay well under the 400-line ceiling (`BLK-W5-02`).
class CallRecoveryCoordinator {
  const CallRecoveryCoordinator({
    required this.callSdk,
    required this.webRtc,
    required this.callKit,
    required this.androidCall,
    required this.readState,
    required this.writeState,
    required this.isMounted,
    required this.readConversations,
    required this.onTriggerIceRestart,
  });

  final ChatCallSdk callSdk;
  final WebRtcMediaBridge webRtc;
  final CallKitBridge callKit;
  final AndroidCallBridge androidCall;
  final CallSessionView Function() readState;
  final void Function(CallSessionView next) writeState;
  final bool Function() isMounted;
  final List<ConversationSummaryDto>? Function() readConversations;
  final Future<void> Function() onTriggerIceRestart;

  /// Handles recovery-specific call events; returns `true` when consumed.
  Future<bool> tryHandleSignal(CallSignalEventDto event) async {
    final kind = event.eventType.trim().toUpperCase();
    switch (kind) {
      case 'ACTIVE_CALL_RECOVERY':
        await _handleActiveCallRecovery(event);
        return true;
      case 'WS_RECONNECTED_DURING_CALL':
        await _handleWsReconnected(event);
        return true;
      case 'PEER_RECONNECTING':
        _handlePeerReconnecting(event);
        return true;
      case 'ICE_RESTART':
        await _handleIceRestart(event);
        return true;
      default:
        return false;
    }
  }

  /// Resolves a clean peer display name, filtering raw UUIDs via the local conversation list.
  String resolvePeerDisplayName({
    required String rawName,
    required String conversationId,
  }) {
    final trimmed = rawName.trim();
    if (trimmed.isNotEmpty && trimmed != 'Người dùng' && !looksLikeRawUuid(trimmed)) {
      return trimmed;
    }
    if (conversationId.isNotEmpty) {
      final list = readConversations();
      final match = list?.where((c) => c.id == conversationId && !c.isGroup).firstOrNull;
      final title = match?.title.trim() ?? '';
      if (title.isNotEmpty && !looksLikeRawUuid(title)) {
        return title;
      }
    }
    return trimmed == 'Người dùng' ? trimmed : 'Cuộc gọi';
  }

  /// Enriches inbound invite payloads when `caller_display_name` is missing or a raw UUID.
  CallSignalEventDto enrichIncomingSignalEvent(CallSignalEventDto event) {
    final kind = event.eventType.trim().toUpperCase();
    if (kind != 'INCOMING_INVITE' && kind != 'INVITE') return event;
    final parsed = ParsedCallSignalPayload.parse(event.payloadJson);
    final rawName = parsed.callerDisplayName ?? '';
    final resolved = resolvePeerDisplayName(
      rawName: rawName,
      conversationId: parsed.conversationId ?? '',
    );
    if (resolved == rawName) return event;
    try {
      final decoded = jsonDecode(event.payloadJson);
      if (decoded is! Map<Object?, Object?>) return event;
      final updated = <String, Object?>{
        for (final entry in decoded.entries)
          if (entry.key is String) entry.key! as String: entry.value,
        'caller_display_name': resolved,
      };
      return CallSignalEventDto(
        callId: event.callId,
        eventType: event.eventType,
        payloadJson: jsonEncode(updated),
      );
    } on FormatException {
      return event;
    }
  }

  Future<void> _handleActiveCallRecovery(CallSignalEventDto event) async {
    if (event.callId.isEmpty) return;
    final current = readState();
    if (current.phase != CallUiPhase.idle && current.phase != CallUiPhase.ended) {
      return;
    }
    final parsed = ParsedCallSignalPayload.parse(event.payloadJson);
    final conversationId = parsed.conversationId ?? '';
    final peerUserId = parsed.peerUserId ?? 'peer';
    final peerDisplayName = resolvePeerDisplayName(
      rawName: parsed.peerDisplayName ?? '',
      conversationId: conversationId,
    );
    final mediaKind = parsed.mediaKind ?? CallMediaKind.audio;
    final videoEnabled = mediaKind == CallMediaKind.video;
    final isIncoming = (parsed.role ?? '').trim().toUpperCase() == 'CALLEE';

    writeState(
      CallSessionView(
        callId: event.callId,
        conversationId: conversationId,
        peerUserId: peerUserId,
        peerDisplayName: peerDisplayName,
        mediaKind: mediaKind,
        phase: CallUiPhase.reconnecting,
        isIncoming: isIncoming,
        controls: CallMediaControlsState(cameraEnabled: videoEnabled),
        remoteMedia: RemoteCallMediaState(cameraEnabled: videoEnabled),
        startedAtMs: parsed.startedAtMs ?? DateTime.now().millisecondsSinceEpoch,
        connectedAtMs: parsed.answeredAtMs,
        graceTimeoutSecs: parsed.graceRemainingSecs,
      ),
    );

    try {
      final config = await callSdk.getIceServers();
      if (!_isSameActiveCall(event.callId)) return;
      final iceServers = config.iceServers.map(IceServerViewDto.fromSdk).toList();
      final offer = await webRtc.createOffer(
        callId: event.callId,
        videoEnabled: videoEnabled,
        iceServers: iceServers.map((s) => s.toWebRtcMap()).toList(),
      );
      if (!_isSameActiveCall(event.callId)) return;
      writeState(
        readState().copyWith(
          localTextureId: offer.localTextureId,
          remoteTextureId: offer.remoteTextureId,
          iceServers: iceServers,
        ),
      );
      await callSdk.callSendIceRestart(
        callId: event.callId,
        sdp: offer.sdp,
        isAnswer: false,
      );
      if (!_isSameActiveCall(event.callId)) return;
      await androidCall.startCallForegroundService(
        callId: event.callId,
        hasVideo: videoEnabled,
        callerName: peerDisplayName,
      );
    } on Object catch (error) {
      if (_isSameActiveCall(event.callId)) {
        writeState(readState().copyWith(errorMessage: resolveCoreErrorMessage(error)));
      }
    }
  }

  Future<void> _handleWsReconnected(CallSignalEventDto event) async {
    final current = readState();
    if (!current.isActiveSession || current.callId != event.callId) {
      return;
    }
    await onTriggerIceRestart();
  }

  void _handlePeerReconnecting(CallSignalEventDto event) {
    final current = readState();
    if (!current.isActiveSession || current.callId != event.callId) {
      return;
    }
    final parsed = ParsedCallSignalPayload.parse(event.payloadJson);
    writeState(
      current.copyWith(
        phase: CallUiPhase.reconnecting,
        peerReconnecting: true,
        graceTimeoutSecs: parsed.graceTimeoutSecs,
      ),
    );
  }

  Future<void> _handleIceRestart(CallSignalEventDto event) async {
    final current = readState();
    if (!current.isActiveSession || current.callId != event.callId) {
      return;
    }
    final parsed = ParsedCallSignalPayload.parse(event.payloadJson);
    final sdp = parsed.sdp;

    try {
      if (!parsed.isAnswer) {
        if (sdp != null && sdp.isNotEmpty) {
          await webRtc.setRemoteDescription(callId: event.callId, sdp: sdp, isOffer: true);
          if (!_isSameActiveCall(event.callId)) return;
          final answerSdp = await webRtc.createIceRestartAnswer(
            callId: event.callId,
            remoteSdpOffer: sdp,
          );
          if (!_isSameActiveCall(event.callId)) return;
          await callSdk.callSendIceRestart(
            callId: event.callId,
            sdp: answerSdp,
            isAnswer: true,
          );
          if (!_isSameActiveCall(event.callId)) return;
        }
      } else {
        if (sdp != null && sdp.isNotEmpty) {
          await webRtc.setRemoteDescription(callId: event.callId, sdp: sdp, isOffer: false);
          if (!_isSameActiveCall(event.callId)) return;
        }
        await callKit.reportCallConnected(callId: event.callId);
        if (!_isSameActiveCall(event.callId)) return;
      }

      final latest = readState();
      writeState(
        latest.copyWith(
          phase: CallUiPhase.active,
          connectedAtMs: latest.connectedAtMs ?? DateTime.now().millisecondsSinceEpoch,
          peerReconnecting: false,
          clearGraceTimeout: true,
          clearError: true,
        ),
      );
    } on Object catch (error) {
      if (_isSameActiveCall(event.callId)) {
        writeState(readState().copyWith(errorMessage: resolveCoreErrorMessage(error)));
      }
    }
  }

  bool _isSameActiveCall(String callId) {
    if (!isMounted()) return false;
    final current = readState();
    return current.callId == callId && current.isActiveSession;
  }
}
