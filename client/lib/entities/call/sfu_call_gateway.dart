import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Descriptor returned when joining or upgrading into an SFU group call (`ADR-009`, `US-025`, `US-026`).
class SfuJoinInfo {
  const SfuJoinInfo({
    required this.callId,
    required this.roomId,
    required this.sfuSignalingEndpoint,
    required this.callJoinToken,
    required this.participantUserIds,
    this.expiresInSecs = 300,
    this.canPublish = true,
    this.canScreenShare = true,
    this.sframeRequired = false,
  });

  final String callId;
  final String roomId;
  final String sfuSignalingEndpoint;
  final String callJoinToken;
  final List<String> participantUserIds;
  final int expiresInSecs;
  final bool canPublish;
  final bool canScreenShare;
  final bool sframeRequired;
}

/// Normalized SFU signaling event pushed from `core-sdk` (wired in Wave 3 `WP-28b`).
class SfuEventEnvelope {
  const SfuEventEnvelope({
    required this.roomId,
    required this.eventType,
    this.peerUserId = '',
    this.payload = const <String, Object?>{},
  });

  final String roomId;
  final String eventType;
  final String peerUserId;
  final Map<String, Object?> payload;
}

/// Abstract SFU Control Plane gateway decoupling `WP-27b` UI/Controller from Wave 3 FRB `WP-28b`.
abstract interface class SfuCallGateway {
  Stream<SfuEventEnvelope> watchSfuEvents();

  Future<SfuJoinInfo> joinGroupCall({
    required String conversationId,
    required bool videoEnabled,
  });

  Future<SfuJoinInfo> callUpgradeToSfu({
    required String callId,
    required List<String> inviteUserIds,
  });

  Future<String> sfuSendControl({
    required String roomId,
    required String action,
    required Map<String, Object?> params,
  });

  Future<void> sfuUpdateViewport({
    required String roomId,
    required List<String> visibleProducerIds,
    required bool isAppMinimized,
  });

  Future<void> closeProducer({
    required String roomId,
    required String producerId,
  });

  Future<void> leaveGroupCall({required String roomId});
}

/// Default standalone Wave 2 fallback until Wave 3 (`WP-28b`) wires FRB v2 `core-sdk` SFU APIs.
class FallbackSfuCallGateway implements SfuCallGateway {
  const FallbackSfuCallGateway();

  @override
  Stream<SfuEventEnvelope> watchSfuEvents() => const Stream<SfuEventEnvelope>.empty();

  @override
  Future<SfuJoinInfo> joinGroupCall({
    required String conversationId,
    required bool videoEnabled,
  }) {
    return Future<SfuJoinInfo>.error(
      UnimplementedError('joinGroupCall requires Wave 3 WP-28b FRB wiring.'),
    );
  }

  @override
  Future<SfuJoinInfo> callUpgradeToSfu({
    required String callId,
    required List<String> inviteUserIds,
  }) {
    return Future<SfuJoinInfo>.error(
      UnimplementedError('callUpgradeToSfu requires Wave 3 WP-28b FRB wiring.'),
    );
  }

  @override
  Future<String> sfuSendControl({
    required String roomId,
    required String action,
    required Map<String, Object?> params,
  }) {
    return Future<String>.error(
      UnimplementedError('sfuSendControl requires Wave 3 WP-28b FRB wiring.'),
    );
  }

  @override
  Future<void> sfuUpdateViewport({
    required String roomId,
    required List<String> visibleProducerIds,
    required bool isAppMinimized,
  }) {
    return Future<void>.error(
      UnimplementedError('sfuUpdateViewport requires Wave 3 WP-28b FRB wiring.'),
    );
  }

  @override
  Future<void> closeProducer({
    required String roomId,
    required String producerId,
  }) =>
      Future<void>.value();

  @override
  Future<void> leaveGroupCall({required String roomId}) => Future<void>.value();
}

/// Riverpod provider exposing [SfuCallGateway]; overridden by `WP-28b` and unit/widget tests.
final sfuCallGatewayProvider = Provider<SfuCallGateway>(
  (ref) => const FallbackSfuCallGateway(),
);
