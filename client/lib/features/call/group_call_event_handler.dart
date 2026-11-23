import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/features/call/group_call_session_coordinator.dart';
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

/// Stateless SFU event transition processor for [GroupCallController] (`US-025`..`US-029`).
class GroupCallEventHandler {
  const GroupCallEventHandler({
    required this.webRtc,
    required this.sorter,
  });

  final WebRtcMediaBridge webRtc;
  final SfuParticipantSorter sorter;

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
        return _onNewProducer(current, event);
      case 'PRODUCER_CLOSED':
        return _onProducerClosed(current, event);
      case 'ACTIVE_SPEAKERS':
        return _onActiveSpeakers(current, event);
      case 'AUDIO_FIRST_FALLBACK':
      case 'STREAM_AUDIO_FIRST':
        return _onAudioFirstFallback(current, event, localUserId);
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
    final producerId = SfuPayloadReader.readString(
      event.payload,
      const <String>['producer_id', 'producerId'],
    );
    final texId =
        cameraEnabled ? await webRtc.createRendererTexture(width: 320, height: 180) : null;
    final updated = <SfuParticipantView>[
      ...current.participants,
      SfuParticipantView(
        userId: userId,
        displayName: displayName,
        producerId: producerId ?? 'video-$userId',
        audioConsumerId: 'audio-$userId',
        videoConsumerId: 'vc-$userId',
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
    return _transition(
      current.copyWith(
        participants: next,
        clearPinnedUser: current.pinnedUserId == userId,
        clearActiveScreenShare: clearShare,
        emptyRoomCountdownSecs:
            next.length <= 1 ? (current.emptyRoomCountdownSecs ?? kEmptyRoomTimeoutSecs) : null,
        clearEmptyRoomCountdown: next.length > 1,
      ),
      scheduleViewport: true,
    );
  }

  Future<SfuEventTransition> _onNewProducer(
    GroupCallSessionState current,
    SfuEventEnvelope event,
  ) async {
    final kind =
        SfuPayloadReader.readString(event.payload, const <String>['kind'])?.toLowerCase() ??
            'video';
    final producerId = SfuPayloadReader.readString(
          event.payload,
          const <String>['producer_id', 'producerId'],
        ) ??
        '${event.peerUserId}-$kind';
    if (kind == 'screen_share' || kind == 'screenshare' || kind == 'screen') {
      return _attachScreenShareProducer(current, event, producerId);
    }
    final next = <SfuParticipantView>[];
    for (final p in current.participants) {
      if (p.userId == event.peerUserId) {
        final texId = p.textureId ?? await webRtc.createRendererTexture(width: 320, height: 180);
        next.add(
          p.copyWith(
            producerId: producerId,
            cameraEnabled: true,
            textureId: texId,
            trackHealth: SfuTrackHealth.normal,
          ),
        );
      } else {
        next.add(p);
      }
    }
    return _transition(current.copyWith(participants: next), scheduleViewport: true);
  }

  Future<SfuEventTransition> _attachScreenShareProducer(
    GroupCallSessionState current,
    SfuEventEnvelope event,
    String producerId,
  ) async {
    final texId = await webRtc.createRendererTexture(width: 1280, height: 720);
    final title = SfuPayloadReader.readString(
          event.payload,
          const <String>['source_title', 'sourceTitle', 'title'],
        ) ??
        'Shared screen';
    final sharer = current.participants.where((p) => p.userId == event.peerUserId).firstOrNull;
    final dpi = SfuPayloadReader.readInt(
          event.payload,
          const <String>['dpi_scale_percent', 'dpiScalePercent'],
        ) ??
        100;
    return _transition(
      current.copyWith(
        activeScreenShare: ActiveScreenShareView(
          sharerUserId: event.peerUserId,
          sharerDisplayName: sharer?.displayName ?? event.peerUserId,
          sourceId: producerId,
          sourceTitle: title,
          dpiScalePercent: dpi,
          textureId: texId,
        ),
      ),
      scheduleViewport: true,
    );
  }

  Future<SfuEventTransition> _onProducerClosed(
    GroupCallSessionState current,
    SfuEventEnvelope event,
  ) async {
    final producerId = SfuPayloadReader.readString(
      event.payload,
      const <String>['producer_id', 'producerId', 'source_id', 'sourceId'],
    );
    final kind = SfuPayloadReader.readString(event.payload, const <String>['kind'])?.toLowerCase();
    final activeShare = current.activeScreenShare;
    final closesShare = activeShare != null &&
        (kind == 'screen_share' ||
            kind == 'screen' ||
            activeShare.sourceId == producerId ||
            (producerId == null && activeShare.sharerUserId == event.peerUserId));
    if (closesShare) {
      if (activeShare.textureId != null) {
        await webRtc.disposeRendererTexture(textureId: activeShare.textureId!);
      }
      return _transition(
        current.copyWith(
          clearActiveScreenShare: true,
          bannerNoticeKey: L10nKeys.screenShareWindowClosedNotice,
        ),
        scheduleViewport: true,
      );
    }
    final next = <SfuParticipantView>[];
    for (final p in current.participants) {
      if (p.userId == event.peerUserId || (producerId != null && p.producerId == producerId)) {
        if (p.textureId != null) await webRtc.disposeRendererTexture(textureId: p.textureId!);
        next.add(p.copyWith(cameraEnabled: false, clearTextureId: true));
      } else {
        next.add(p);
      }
    }
    return _transition(current.copyWith(participants: next), scheduleViewport: true);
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

  Future<SfuEventTransition> _onAudioFirstFallback(
    GroupCallSessionState current,
    SfuEventEnvelope event,
    String localUserId,
  ) async {
    final active = SfuPayloadReader.readBool(
          event.payload,
          const <String>['audio_first_fallback_active', 'audioFirstFallbackActive', 'active'],
        ) ??
        true;
    final targetUserId = SfuPayloadReader.readString(
          event.payload,
          const <String>['peer_user_id', 'peerUserId', 'user_id'],
        ) ??
        event.peerUserId.trim();
    final isSelf = SfuPayloadReader.readBool(event.payload, const <String>['self']) ??
        (targetUserId.isNotEmpty && targetUserId == localUserId);
    final updated = <SfuParticipantView>[];
    for (final p in current.participants) {
      if (targetUserId.isNotEmpty && p.userId == targetUserId) {
        if (active && p.textureId != null) {
          await webRtc.disposeRendererTexture(textureId: p.textureId!);
        }
        updated.add(
          p.copyWith(
            trackHealth: active ? SfuTrackHealth.audioFirst : SfuTrackHealth.normal,
            clearTextureId: active,
          ),
        );
      } else {
        updated.add(p);
      }
    }
    return _transition(
      current.copyWith(
        participants: updated,
        localSelfAudioFirst: isSelf ? active : current.localSelfAudioFirst,
      ),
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
