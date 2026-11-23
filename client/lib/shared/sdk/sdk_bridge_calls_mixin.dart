import 'dart:async';

import 'package:chat_client/shared/sdk/sdk_bridge_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;

/// Phase 2 Call Signaling (1-1 P2P) and Store Safety operations for [FrbChatCoreSdk] (`WP-19b`).
mixin FrbCallOperationsMixin {
  frb_gen.RustLibApi get frbApi;

  Stream<frb_events.CoreEventEnvelope> get rawFrbEvents;

  Future<T> guardFrbCall<T>(Future<T> Function() action);

  Stream<CallSignalEventDto>? _callEventsBroadcast;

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

  Future<void> deleteAccount({required String currentPassword}) {
    return guardFrbCall(
      () => frbApi.crateApiAuthDeleteAccount(currentPassword: currentPassword),
    );
  }
}
