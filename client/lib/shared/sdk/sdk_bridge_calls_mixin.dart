import 'dart:async';

import 'package:chat_client/shared/sdk/sdk_bridge_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_sfu_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;

/// Phase 2 Call Signaling (1-1 P2P), Phase 3 SFU Control Plane, and Store Safety operations
/// for [FrbChatCoreSdk] (`WP-19b`, `WP-28b`).
mixin FrbCallOperationsMixin {
  frb_gen.RustLibApi get frbApi;

  Stream<frb_events.CoreEventEnvelope> get rawFrbEvents;

  Future<T> guardFrbCall<T>(Future<T> Function() action);

  Stream<CallSignalEventDto>? _callEventsBroadcast;
  Stream<SfuSignalEventDto>? _sfuEventsBroadcast;

  Stream<SfuSignalEventDto> watchSfuEvents() {
    return _sfuEventsBroadcast ??= rawFrbEvents
        .transform<SfuSignalEventDto>(
          StreamTransformer<frb_events.CoreEventEnvelope, SfuSignalEventDto>.fromHandlers(
            handleData: (envelope, sink) {
              if (envelope.kind == frb_events.CoreEventKind.sfuEventReceived &&
                  envelope.roomId != null &&
                  envelope.sfuEventType != null) {
                sink.add(
                  SfuSignalEventDto(
                    roomId: envelope.roomId!,
                    eventType: envelope.sfuEventType!,
                    peerUserId: envelope.sfuPeerUserId ?? '',
                    jsonPayload: envelope.sfuJsonPayload ?? '{}',
                  ),
                );
              }
            },
            handleError: (error, stackTrace, sink) {
              sink.addError(mapFrbError(error), stackTrace);
            },
          ),
        )
        .asBroadcastStream();
  }

  Stream<CallSignalEventDto> watchCallEvents() {
    return _callEventsBroadcast ??= rawFrbEvents
        .transform<CallSignalEventDto>(
          StreamTransformer<frb_events.CoreEventEnvelope, CallSignalEventDto>.fromHandlers(
            handleData: (envelope, sink) {
              final callEvent = envelope.callEvent;
              if (envelope.kind == frb_events.CoreEventKind.callSignalReceived &&
                  callEvent != null) {
                sink.add(fromFrbCallSignalEvent(callEvent));
              }
            },
            handleError: (error, stackTrace, sink) {
              sink.addError(mapFrbError(error), stackTrace);
            },
          ),
        )
        .asBroadcastStream();
  }

  Future<IceServersConfigDto> getIceServers() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiCallsGetIceServers();
      return fromFrbIceServersConfig(raw);
    });
  }

  Future<String> callStart1to1({
    required String conversationId,
    required CallMediaKindDto mediaKind,
    required String sdpOffer,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiCallsCallStart1To1(
        convId: conversationId,
        mediaKind: toFrbCallMediaKind(mediaKind),
        sdpOffer: sdpOffer,
      ),
    );
  }

  Future<void> callAnswer({
    required String callId,
    required String sdpAnswer,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiCallsCallAnswer(
        callId: callId,
        sdpAnswer: sdpAnswer,
      ),
    );
  }

  Future<void> callReject({
    required String callId,
    required String reason,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiCallsCallReject(
        callId: callId,
        reason: reason,
      ),
    );
  }

  Future<void> callHangup({
    required String callId,
    required String reason,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiCallsCallHangup(
        callId: callId,
        reason: reason,
      ),
    );
  }

  Future<void> callSendIceCandidate({
    required String callId,
    required IceCandidateDto candidate,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiCallsCallSendIceCandidate(
        callId: callId,
        candidate: toFrbIceCandidate(candidate),
      ),
    );
  }

  Future<void> callSendIceRestart({
    required String callId,
    required String sdp,
    required bool isAnswer,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiCallsCallSendIceRestart(
        callId: callId,
        sdp: sdp,
        isAnswer: isAnswer,
      ),
    );
  }

  Future<void> callUpdateMediaState({
    required String callId,
    required CallMediaStateDto state,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiCallsCallUpdateMediaState(
        callId: callId,
        state: toFrbCallMediaState(state),
      ),
    );
  }

  Future<void> handleIncomingCallPush({
    required String callId,
    required String conversationId,
    required String callerUserId,
    required String callerDisplayName,
    required CallMediaKindDto mediaKind,
    required int createdAtMs,
    String? sdpOffer,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiCallsHandleIncomingCallPush(
        callId: callId,
        conversationId: conversationId,
        callerUserId: callerUserId,
        callerDisplayName: callerDisplayName,
        mediaKind: toFrbCallMediaKind(mediaKind),
        createdAtMs: createdAtMs,
        sdpOffer: sdpOffer,
      ),
    );
  }

  Future<String> reportAbuse(AbuseReportInputDto input) {
    return guardFrbCall(
      () => frbApi.crateApiContactsReportAbuse(req: toFrbAbuseReportInput(input)),
    );
  }

  Future<SfuJoinInfoDto> callJoinGroupSfu({
    required String conversationId,
    required bool videoEnabled,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiCallsCallJoinGroupSfu(
        conversationId: conversationId,
        videoEnabled: videoEnabled,
      );
      return fromFrbSfuJoinInfo(raw);
    });
  }

  Future<void> callLeaveGroupSfu({required String roomId}) {
    return guardFrbCall(() => frbApi.crateApiCallsCallLeaveGroupSfu(roomId: roomId));
  }

  Future<SfuJoinInfoDto> callUpgradeToSfu({
    required String callId,
    required List<String> inviteUserIds,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiCallsCallUpgradeToSfu(
        callId: callId,
        inviteUserIds: inviteUserIds,
      );
      return fromFrbSfuJoinInfo(raw);
    });
  }

  Future<String> sfuSendControl({
    required String roomId,
    required String action,
    required String jsonParams,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiCallsSfuSendControl(
        roomId: roomId,
        action: action,
        jsonParams: jsonParams,
      ),
    );
  }

  Future<void> sfuUpdateViewport({
    required String roomId,
    required List<String> visibleProducerIds,
    required bool isAppMinimized,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiCallsSfuUpdateViewport(
        roomId: roomId,
        visibleProducerIds: visibleProducerIds,
        isAppMinimized: isAppMinimized,
      ),
    );
  }

  Future<void> deleteAccount({required String currentPassword}) {
    return guardFrbCall(
      () => frbApi.crateApiAuthDeleteAccount(currentPassword: currentPassword),
    );
  }
}
