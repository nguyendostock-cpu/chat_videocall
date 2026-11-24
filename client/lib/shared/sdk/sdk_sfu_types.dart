/// SDK-layer SFU room join metadata mapped from `core-sdk` FRB `SfuJoinInfoDto` (`US-025`, `US-026`).
class SfuJoinInfoDto {
  const SfuJoinInfoDto({
    required this.callId,
    required this.roomId,
    required this.sfuEndpoint,
    required this.callJoinToken,
    required this.expiresInSecs,
    required this.participantUserIds,
    this.canPublish = true,
    this.canScreenShare = true,
    this.sframeRequired = false,
  });

  final String callId;
  final String roomId;
  final String sfuEndpoint;
  final String callJoinToken;
  final int expiresInSecs;
  final List<String> participantUserIds;
  final bool canPublish;
  final bool canScreenShare;
  final bool sframeRequired;

  @override
  String toString() => 'SfuJoinInfoDto(callId: $callId, roomId: $roomId, '
      'participants: ${participantUserIds.length}, callJoinToken: [REDACTED])';
}

/// Normalized SFU push/renegotiation event streamed over `ChatCallSdk.watchSfuEvents`.
class SfuSignalEventDto {
  const SfuSignalEventDto({
    required this.roomId,
    required this.eventType,
    required this.jsonPayload,
    this.peerUserId = '',
  });

  final String roomId;
  final String eventType;
  final String peerUserId;
  final String jsonPayload;
}
