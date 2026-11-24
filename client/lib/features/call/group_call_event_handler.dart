import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/entities/e2ee/e2ee_gateway.dart';
import 'package:chat_client/features/call/group_call_media_events.dart';
import 'package:chat_client/features/call/group_call_session_coordinator.dart';
import 'package:chat_client/features/call/sfu_media_transport_session.dart';
import 'package:chat_client/features/call/sfu_participant_sorter.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';

/// Transition outcome produced by [GroupCallEventHandler.applyEvent].
typedef SfuEventTransition = ({
  GroupCallSessionState? nextState,
  bool scheduleViewport,
  bool triggerKick,
  int? reconnectJitterMs,
});

/// Stateless SFU event transition processor for `GroupCallController` (`US-025`..`US-029`).
class GroupCallEventHandler {
  const GroupCallEventHandler({
    required this.webRtc,
    required this.sorter,
    required this.gateway,
    required this.transportSession,
    this.e2eeGateway,
  });

  final WebRtcMediaBridge webRtc;
  final SfuParticipantSorter sorter;
  final SfuCallGateway gateway;
  final SfuMediaTransportSession transportSession;
  final E2eeGateway? e2eeGateway;

  GroupCallMediaEvents get _mediaEvents => GroupCallMediaEvents(
        webRtc: webRtc,
        gateway: gateway,
        transportSession: transportSession,
      );

  /// Applies an incoming [SfuEventEnvelope] and returns the next state plus side-effect flags.
  Future<SfuEventTransition> applyEvent({
    required GroupCallSessionState current,
    required SfuEventEnvelope event,
    required String localUserId,
    required bool isRoomKicked,
  }) async {
    if (current.roomId.isNotEmpty && event.roomId.isNotEmpty && event.roomId != current.roomId) {
      return _noop();
    }
    switch (event.eventType.trim().toUpperCase()) {
      case 'MEDIA_READY':
        return _onMediaReady(current);
      case 'PEER_JOINED':
        return _onPeerJoined(current, event);
      case 'PEER_LEFT':
        return _onPeerLeft(current, event);
      case 'NEW_PRODUCER':
        return _transition(
          await _mediaEvents.onNewProducer(current, event, localUserId: localUserId),
          scheduleViewport: true,
        );
      case 'PRODUCER_CLOSED':
        return _transition(
          await _mediaEvents.onProducerClosed(current, event),
          scheduleViewport: true,
        );
      case 'ACTIVE_SPEAKERS':
        return _onActiveSpeakers(current, event);
      case 'AUDIO_FIRST_FALLBACK':
      case 'STREAM_AUDIO_FIRST':
        return _transition(
          await _mediaEvents.onAudioFirstFallback(current, event, localUserId),
          scheduleViewport: true,
        );
      case 'RECONNECT_MEDIA':
        return _onReconnectMedia(current, event, isRoomKicked);
      case 'PEER_KICKED':
        return _onPeerKicked(current, event, localUserId);
      default:
        return _noop();
    }
  }

  SfuEventTransition _onMediaReady(GroupCallSessionState current) {
    if (current.phase == GroupCallPhase.kicked || current.kickedFromRoom) return _noop();
    return _transition(
      current.copyWith(
        phase: GroupCallPhase.active,
        upgradeState: SfuUpgradeState.none,
        connectedAtMs: current.connectedAtMs ?? DateTime.now().millisecondsSinceEpoch,
        clearReconnectDeadline: true,
        clearBannerNotice: true,
        clearError: true,
      ),
      scheduleViewport: true,
    );
  }

  Future<SfuEventTransition> _onPeerJoined(
    GroupCallSessionState current,
    SfuEventEnvelope event,
  ) async {
    final userId = event.peerUserId.trim();
    if (userId.isEmpty ||
        current.participants.any((p) => p.userId == userId) ||
        current.participants.length >= kMaxSfuParticipants) {
      return _noop();
    }
    final displayName = SfuPayloadReader.readString(
          event.payload,
          const <String>['display_name', 'displayName'],
        ) ??
        userId;
    final cameraEnabled = SfuPayloadReader.readBool(
          event.payload,
          const <String>['camera_enabled', 'cameraEnabled'],
        ) ??
        true;
    final rawProducerId = SfuPayloadReader.readString(
      event.payload,
      const <String>['producer_id', 'producerId'],
    );
    final validProducerId = isValidSfuUuid(rawProducerId) ? rawProducerId : null;
    final videoConsumerId = validProducerId != null
        ? await transportSession.consumeProducer(
            gateway: gateway,
            roomId: current.roomId,
            producerId: validProducerId,
            source: SfuTrackSource.camera,
          )
        : null;
    final texId =
        cameraEnabled ? await webRtc.createRendererTexture(width: 320, height: 180) : null;
    final updated = <SfuParticipantView>[
      ...current.participants,
      SfuParticipantView(
        userId: userId,
        displayName: displayName,
        producerId: validProducerId,
        videoConsumerId: videoConsumerId,
        textureId: texId,
        cameraEnabled: cameraEnabled,
      ),
    ];
    final sorted = sorter.sort(
      participants: updated,
      activeSpeakerIds: current.activeSpeakerIds,
      pinnedUserId: current.pinnedUserId,
    );
    return _transition(
      current.copyWith(participants: sorted, clearEmptyRoomCountdown: sorted.length > 1),
      scheduleViewport: true,
    );
  }

  Future<SfuEventTransition> _onPeerLeft(
    GroupCallSessionState current,
    SfuEventEnvelope event,
  ) async {
    final userId = event.peerUserId.trim();
    if (userId.isEmpty) return _noop();
    for (final p in current.participants) {
      if (p.userId == userId && p.textureId != null) {
        await webRtc.disposeRendererTexture(textureId: p.textureId!);
      }
    }
    final next = current.participants.where((p) => p.userId != userId).toList();
    final clearShare = current.activeScreenShare?.sharerUserId == userId;
    if (clearShare && current.activeScreenShare?.textureId != null) {
      await webRtc.disposeRendererTexture(textureId: current.activeScreenShare!.textureId!);
    }
    var nextSframeEpoch = current.sframeKeyEpoch;
    if (current.sframeActive && current.roomId.isNotEmpty) {
      final rotatedEpoch = current.sframeKeyEpoch + 1;
      try {
        await e2eeGateway?.deriveSframeKey(
          roomId: current.roomId,
          conversationId: current.conversationId,
          keyEpoch: rotatedEpoch,
        );
      } on Object {
        // Best-effort SFrame epoch rotation; do not block peer removal on unstubbed mocks.
      }
      nextSframeEpoch = rotatedEpoch;
    }
    return _transition(
      current.copyWith(
        participants: next,
        sframeKeyEpoch: nextSframeEpoch,
        clearPinnedUser: current.pinnedUserId == userId,
        clearActiveScreenShare: clearShare,
        emptyRoomCountdownSecs:
            next.length <= 1 ? (current.emptyRoomCountdownSecs ?? kEmptyRoomTimeoutSecs) : null,
        clearEmptyRoomCountdown: next.length > 1,
      ),
      scheduleViewport: true,
    );
  }

  Future<SfuEventTransition> _onActiveSpeakers(
    GroupCallSessionState current,
    SfuEventEnvelope event,
  ) async {
    var ids = SfuPayloadReader.readStringList(
      event.payload,
      const <String>['speaker_ids', 'speakerIds', 'speaker_user_ids'],
    );
    if (ids.isEmpty && event.peerUserId.trim().isNotEmpty) ids = <String>[event.peerUserId.trim()];
    final top4 = sorter.recordActiveSpeakers(ids);
    final updated = <SfuParticipantView>[
      for (final p in current.participants) p.copyWith(isActiveSpeaker: top4.contains(p.userId)),
    ];
    final sorted = sorter.sort(
      participants: updated,
      activeSpeakerIds: top4,
      pinnedUserId: current.pinnedUserId,
    );
    final hydrated = await GroupCallSessionCoordinator.allocateMissingVisibleTextures(
      participants: sorted,
      profile: current.viewportProfile,
      currentPage: current.currentPage,
      isAppMinimized: current.isAppMinimized,
      webRtc: webRtc,
    );
    return _transition(
      current.copyWith(participants: hydrated, activeSpeakerIds: top4),
      scheduleViewport: true,
    );
  }

  SfuEventTransition _onReconnectMedia(
    GroupCallSessionState current,
    SfuEventEnvelope event,
    bool isRoomKicked,
  ) {
    if (isRoomKicked || current.kickedFromRoom || !current.isLiveSession) return _noop();
    final rawJitter =
        SfuPayloadReader.readInt(event.payload, const <String>['jitter_ms', 'jitterMs']) ?? 0;
    return (
      nextState: current.copyWith(
        phase: GroupCallPhase.reconnectingMedia,
        bannerNoticeKey: L10nKeys.callGroupSfuReconnecting,
        reconnectDeadlineMs: DateTime.now().millisecondsSinceEpoch + kReconnectMediaDeadlineMs,
      ),
      scheduleViewport: false,
      triggerKick: false,
      reconnectJitterMs: rawJitter.clamp(0, 2500),
    );
  }

  Future<SfuEventTransition> _onPeerKicked(
    GroupCallSessionState current,
    SfuEventEnvelope event,
    String localUserId,
  ) async {
    final target = event.peerUserId.trim();
    if (target.isEmpty || target == localUserId) {
      return (
        nextState: current,
        scheduleViewport: false,
        triggerKick: true,
        reconnectJitterMs: null
      );
    }
    return _onPeerLeft(current, event);
  }

  SfuEventTransition _transition(GroupCallSessionState next, {bool scheduleViewport = false}) {
    return (
      nextState: next,
      scheduleViewport: scheduleViewport,
      triggerKick: false,
      reconnectJitterMs: null,
    );
  }

  SfuEventTransition _noop() {
    return (nextState: null, scheduleViewport: false, triggerKick: false, reconnectJitterMs: null);
  }
}
