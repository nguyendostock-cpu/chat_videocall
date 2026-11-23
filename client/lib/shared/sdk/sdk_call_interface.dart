import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_sfu_types.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

export 'package:chat_client/shared/sdk/sdk_sfu_types.dart';

/// Media kind for a 1-1 P2P call (`AUDIO` vs. `VIDEO`).
enum CallMediaKindDto {
  audio,
  video,
}

/// Active call media track toggles synchronized with `core-sdk`.
class CallMediaStateDto {
  const CallMediaStateDto({
    required this.micMuted,
    required this.cameraEnabled,
    required this.screenShareActive,
    required this.audioFirstFallbackActive,
  });

  final bool micMuted;
  final bool cameraEnabled;
  final bool screenShareActive;
  final bool audioFirstFallbackActive;
}

/// Trickle ICE candidate forwarded across the `core-sdk` signaling seam.
class IceCandidateDto {
  const IceCandidateDto({
    required this.candidate,
    required this.sdpMid,
    required this.sdpMlineIndex,
  });

  final String candidate;
  final String sdpMid;
  final int sdpMlineIndex;
}

/// STUN / TURN server descriptor returned by `GET /api/v1/calls/ice-servers`.
class IceServerDto {
  const IceServerDto({
    required this.urls,
    this.username,
    this.credential,
  });

  final List<String> urls;
  final String? username;
  final String? credential;
}

/// ICE server list and credential TTL configuration.
class IceServersConfigDto {
  const IceServersConfigDto({
    required this.ttlSecs,
    required this.iceServers,
  });

  final int ttlSecs;
  final List<IceServerDto> iceServers;
}

/// Incoming call signaling event emitted by `core-sdk` call event stream.
class CallSignalEventDto {
  const CallSignalEventDto({
    required this.callId,
    required this.eventType,
    required this.payloadJson,
  });

  final String callId;
  final String eventType;
  final String payloadJson;
}

/// Input payload for `POST /api/v1/reports` (`US-006`).
class AbuseReportInputDto {
  const AbuseReportInputDto({
    required this.reasonCode,
    this.targetUserId,
    this.conversationId,
    this.messageId,
    this.details,
  });

  final String? targetUserId;
  final String? conversationId;
  final String? messageId;
  final String reasonCode;
  final String? details;
}

/// Phase 2 Call Signaling & Store Safety seam wired to `FrbChatCoreSdk` in Wave 3 (`WP-19b`).
abstract interface class ChatCallSdk {
  Future<IceServersConfigDto> getIceServers();

  Future<String> callStart1to1({
    required String conversationId,
    required CallMediaKindDto mediaKind,
    required String sdpOffer,
  });

  Future<void> callAnswer({
    required String callId,
    required String sdpAnswer,
  });

  Future<void> callReject({
    required String callId,
    required String reason,
  });

  Future<void> callHangup({
    required String callId,
    required String reason,
  });

  Future<void> callSendIceCandidate({
    required String callId,
    required IceCandidateDto candidate,
  });

  Future<void> callSendIceRestart({
    required String callId,
    required String sdp,
    required bool isAnswer,
  });

  Future<void> callUpdateMediaState({
    required String callId,
    required CallMediaStateDto state,
  });

  Future<void> handleIncomingCallPush({
    required String callId,
    required String conversationId,
    required String callerUserId,
    required String callerDisplayName,
    required CallMediaKindDto mediaKind,
    required int createdAtMs,
    String? sdpOffer,
  });

  Future<String> reportAbuse(AbuseReportInputDto input);

  Future<void> deleteAccount({required String currentPassword});

  Future<void> updatePushTokens({String? pushToken, String? voipPushToken});

  Stream<CallSignalEventDto> watchCallEvents();

  // Phase 3 SFU Group Call Control Plane (`WP-28b`)
  Future<SfuJoinInfoDto> callJoinGroupSfu({
    required String conversationId,
    required bool videoEnabled,
  });

  Future<void> callLeaveGroupSfu({required String roomId});

  Future<SfuJoinInfoDto> callUpgradeToSfu({
    required String callId,
    required List<String> inviteUserIds,
  });

  Future<String> sfuSendControl({
    required String roomId,
    required String action,
    required String jsonParams,
  });

  Future<void> sfuUpdateViewport({
    required String roomId,
    required List<String> visibleProducerIds,
    required bool isAppMinimized,
  });

  Stream<SfuSignalEventDto> watchSfuEvents();
}

/// Default Wave 2 fallback implementation until `WP-19b` wires FRB v2 call methods.
class UnimplementedChatCallSdk implements ChatCallSdk {
  const UnimplementedChatCallSdk();

  @override
  Future<IceServersConfigDto> getIceServers() {
    return Future<IceServersConfigDto>.error(
      UnimplementedError('getIceServers requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Future<String> callStart1to1({
    required String conversationId,
    required CallMediaKindDto mediaKind,
    required String sdpOffer,
  }) {
    return Future<String>.error(
      UnimplementedError('callStart1to1 requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Future<void> callAnswer({
    required String callId,
    required String sdpAnswer,
  }) {
    return Future<void>.error(
      UnimplementedError('callAnswer requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Future<void> callReject({
    required String callId,
    required String reason,
  }) {
    return Future<void>.error(
      UnimplementedError('callReject requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Future<void> callHangup({
    required String callId,
    required String reason,
  }) {
    return Future<void>.error(
      UnimplementedError('callHangup requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Future<void> callSendIceCandidate({
    required String callId,
    required IceCandidateDto candidate,
  }) {
    return Future<void>.error(
      UnimplementedError('callSendIceCandidate requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Future<void> callSendIceRestart({
    required String callId,
    required String sdp,
    required bool isAnswer,
  }) {
    return Future<void>.error(
      UnimplementedError('callSendIceRestart requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Future<void> callUpdateMediaState({
    required String callId,
    required CallMediaStateDto state,
  }) {
    return Future<void>.error(
      UnimplementedError('callUpdateMediaState requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Future<void> handleIncomingCallPush({
    required String callId,
    required String conversationId,
    required String callerUserId,
    required String callerDisplayName,
    required CallMediaKindDto mediaKind,
    required int createdAtMs,
    String? sdpOffer,
  }) {
    return Future<void>.error(
      UnimplementedError('handleIncomingCallPush requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Future<String> reportAbuse(AbuseReportInputDto input) {
    return Future<String>.error(
      UnimplementedError('reportAbuse requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Future<void> deleteAccount({required String currentPassword}) {
    return Future<void>.error(
      UnimplementedError('deleteAccount requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Future<void> updatePushTokens({String? pushToken, String? voipPushToken}) {
    return Future<void>.error(
      UnimplementedError('updatePushTokens requires Wave 3 WP-19b wiring.'),
    );
  }

  @override
  Stream<CallSignalEventDto> watchCallEvents() => const Stream<CallSignalEventDto>.empty();

  @override
  Future<SfuJoinInfoDto> callJoinGroupSfu({
    required String conversationId,
    required bool videoEnabled,
  }) =>
      Future<SfuJoinInfoDto>.error(
        UnimplementedError('callJoinGroupSfu requires Wave 3 WP-28b wiring.'),
      );

  @override
  Future<void> callLeaveGroupSfu({required String roomId}) =>
      Future<void>.error(UnimplementedError('callLeaveGroupSfu requires Wave 3 WP-28b wiring.'));

  @override
  Future<SfuJoinInfoDto> callUpgradeToSfu({
    required String callId,
    required List<String> inviteUserIds,
  }) =>
      Future<SfuJoinInfoDto>.error(
        UnimplementedError('callUpgradeToSfu requires Wave 3 WP-28b wiring.'),
      );

  @override
  Future<String> sfuSendControl({
    required String roomId,
    required String action,
    required String jsonParams,
  }) =>
      Future<String>.error(UnimplementedError('sfuSendControl requires Wave 3 WP-28b wiring.'));

  @override
  Future<void> sfuUpdateViewport({
    required String roomId,
    required List<String> visibleProducerIds,
    required bool isAppMinimized,
  }) =>
      Future<void>.error(UnimplementedError('sfuUpdateViewport requires Wave 3 WP-28b wiring.'));

  @override
  Stream<SfuSignalEventDto> watchSfuEvents() => const Stream<SfuSignalEventDto>.empty();
}

/// Riverpod provider exposing [ChatCallSdk], wired by default to [chatCoreSdkProvider] when it
/// implements [ChatCallSdk] (e.g. `FrbChatCoreSdk`), and overridable in tests.
final chatCallSdkProvider = Provider<ChatCallSdk>((ref) {
  try {
    final coreSdk = ref.watch(chatCoreSdkProvider);
    if (coreSdk case final ChatCallSdk callSdk) {
      return callSdk;
    }
  } on Object {
    // Fall back when neither chatCoreSdkProvider nor chatCallSdkProvider is overridden (Riverpod 3 throws ProviderException).
  }
  return const UnimplementedChatCallSdk();
});
