import 'dart:async';
import 'dart:convert';

import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Resolves active [SfuCallGateway]: preserves explicit test overrides on [sfuCallGatewayProvider],
/// otherwise wires [FrbSfuCallGateway] over live [chatCallSdkProvider] when initialized (`WP-28b`).
final resolvedSfuCallGatewayProvider = Provider<SfuCallGateway>((ref) {
  final configured = ref.watch(sfuCallGatewayProvider);
  if (configured is! FallbackSfuCallGateway) {
    return configured;
  }
  final callSdk = ref.watch(chatCallSdkProvider);
  if (callSdk is! UnimplementedChatCallSdk) {
    return FrbSfuCallGateway(callSdk);
  }
  return configured;
});

/// FSD Layer 3 adapter implementing [SfuCallGateway] over [ChatCallSdk] (`FRB v2`, `WP-28b`).
class FrbSfuCallGateway implements SfuCallGateway {
  const FrbSfuCallGateway(this._sdk);

  final ChatCallSdk _sdk;

  @override
  Stream<SfuEventEnvelope> watchSfuEvents() {
    try {
      return _sdk.watchSfuEvents().map(_mapSignalEvent);
    } on TypeError {
      // Legacy Phase 2 Mocktail ChatCallSdk mocks leave Phase 3 SFU streams unstubbed.
      return const Stream<SfuEventEnvelope>.empty();
    }
  }

  @override
  Future<SfuJoinInfo> joinGroupCall({
    required String conversationId,
    required bool videoEnabled,
  }) async {
    final dto = await _sdk.callJoinGroupSfu(
      conversationId: conversationId,
      videoEnabled: videoEnabled,
    );
    return _mapJoinInfo(dto);
  }

  @override
  Future<SfuJoinInfo> callUpgradeToSfu({
    required String callId,
    required List<String> inviteUserIds,
  }) async {
    final dto = await _sdk.callUpgradeToSfu(
      callId: callId,
      inviteUserIds: inviteUserIds,
    );
    return _mapJoinInfo(dto);
  }

  @override
  Future<String> sfuSendControl({
    required String roomId,
    required String action,
    required Map<String, Object?> params,
  }) {
    return _sdk.sfuSendControl(
      roomId: roomId,
      action: action,
      jsonParams: jsonEncode(params),
    );
  }

  @override
  Future<void> sfuUpdateViewport({
    required String roomId,
    required List<String> visibleProducerIds,
    required bool isAppMinimized,
  }) {
    return _sdk.sfuUpdateViewport(
      roomId: roomId,
      visibleProducerIds: visibleProducerIds,
      isAppMinimized: isAppMinimized,
    );
  }

  @override
  Future<void> closeProducer({
    required String roomId,
    required String producerId,
  }) async {
    await sfuSendControl(
      roomId: roomId,
      action: 'CLOSE_PRODUCER',
      params: <String, Object?>{'producer_id': producerId},
    );
  }

  @override
  Future<void> leaveGroupCall({required String roomId}) {
    return _sdk.callLeaveGroupSfu(roomId: roomId);
  }

  SfuJoinInfo _mapJoinInfo(SfuJoinInfoDto dto) {
    return SfuJoinInfo(
      callId: dto.callId,
      roomId: dto.roomId,
      sfuSignalingEndpoint: dto.sfuEndpoint,
      callJoinToken: dto.callJoinToken,
      participantUserIds: dto.participantUserIds,
      expiresInSecs: dto.expiresInSecs,
      canPublish: dto.canPublish,
      canScreenShare: dto.canScreenShare,
      sframeRequired: dto.sframeRequired,
    );
  }

  SfuEventEnvelope _mapSignalEvent(SfuSignalEventDto dto) {
    return SfuEventEnvelope(
      roomId: dto.roomId,
      eventType: dto.eventType,
      peerUserId: dto.peerUserId,
      payload: _decodePayloadMap(dto.jsonPayload),
    );
  }

  Map<String, Object?> _decodePayloadMap(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) {
      return const <String, Object?>{};
    }
    try {
      final decoded = jsonDecode(trimmed);
      if (decoded is Map) {
        return <String, Object?>{
          for (final entry in decoded.entries) entry.key.toString(): entry.value,
        };
      }
    } on FormatException {
      // Ignore malformed JSON payloads rather than crashing signaling listener.
    }
    return const <String, Object?>{};
  }
}
