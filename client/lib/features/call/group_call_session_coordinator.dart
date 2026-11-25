import 'dart:async';

import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/entities/e2ee/e2ee_gateway.dart';
import 'package:chat_client/features/call/sfu_media_transport_session.dart';
import 'package:chat_client/features/call/sfu_participant_sorter.dart';
import 'package:chat_client/features/call/sfu_viewport_debouncer.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';

typedef ActivatedSfuRoom = ({
  List<SfuParticipantView> participants,
  SfuViewportPlan plan,
  ActiveScreenShareView? activeScreenShare,
});

/// Coordinator handling SFU room setup, real UUID `CONSUME`, pin/pause media updates,
/// viewport projection, and `< 3s` media/OS teardown (`<= 350` lines).
class GroupCallSessionCoordinator {
  const GroupCallSessionCoordinator({
    required this.gateway,
    required this.webRtc,
    required this.callKit,
    required this.androidCall,
    required this.sorter,
    required this.transportSession,
    this.e2eeGateway,
  });

  final SfuCallGateway gateway;
  final WebRtcMediaBridge webRtc;
  final CallKitBridge callKit;
  final AndroidCallBridge androidCall;
  final SfuParticipantSorter sorter;
  final SfuMediaTransportSession transportSession;
  final E2eeGateway? e2eeGateway;

  /// Joins SFU (`JOIN`), consumes real UUID `active_producers`, allocates textures, and plans viewport.
  Future<ActivatedSfuRoom> activateRoom({
    required SfuJoinInfo joinInfo,
    required String localUserId,
    required String localDisplayName,
    required bool localVideoEnabled,
    required SfuViewportProfile profile,
    required bool isAppMinimized,
    required List<String> activeSpeakerIds,
    required String? pinnedUserId,
    List<SfuParticipantView> seedParticipants = const <SfuParticipantView>[],
  }) async {
    transportSession.bindRoom(joinInfo.roomId);
    final joinRaw = await gateway.sfuSendControl(
      roomId: joinInfo.roomId,
      action: 'JOIN',
      params: <String, Object?>{'call_join_token': joinInfo.callJoinToken},
    );
    await androidCall.startCallForegroundService(
      callId: joinInfo.roomId,
      hasVideo: localVideoEnabled,
      callerName: localDisplayName,
      isGroup: true,
    );
    final initial = await buildInitialParticipants(
      joinInfo: joinInfo,
      seedParticipants: seedParticipants,
      localUserId: localUserId,
      localDisplayName: localDisplayName,
      localVideoEnabled: localVideoEnabled,
      profile: profile,
      activeSpeakerIds: activeSpeakerIds,
      pinnedUserId: pinnedUserId,
    );
    final hydrated = await _hydrateActiveProducers(
      roomId: joinInfo.roomId,
      localUserId: localUserId,
      participants: initial,
      activeProducers: parseActiveProducersFromJoin(joinRaw),
    );
    final sorted = sorter.sort(
      participants: hydrated.participants,
      activeSpeakerIds: activeSpeakerIds,
      pinnedUserId: pinnedUserId,
    );
    final plan = SfuViewportDebouncer.computePlan(
      roomId: joinInfo.roomId,
      profile: profile,
      requestedPage: 0,
      orderedParticipants: sorted,
      isAppMinimized: isAppMinimized,
      activeScreenShare: hydrated.activeScreenShare,
    );
    return (
      participants: applyViewportPlan(sorted, plan),
      plan: plan,
      activeScreenShare: hydrated.activeScreenShare,
    );
  }

  Future<List<SfuParticipantView>> buildInitialParticipants({
    required SfuJoinInfo joinInfo,
    required List<SfuParticipantView> seedParticipants,
    required String localUserId,
    required String localDisplayName,
    required bool localVideoEnabled,
    required SfuViewportProfile profile,
    required List<String> activeSpeakerIds,
    required String? pinnedUserId,
  }) async {
    if (seedParticipants.isNotEmpty) {
      return sorter.sort(
        participants: seedParticipants,
        activeSpeakerIds: activeSpeakerIds,
        pinnedUserId: pinnedUserId,
      );
    }
    final built = <SfuParticipantView>[];
    final ids = <String>{...joinInfo.participantUserIds, localUserId}.toList();
    var allocated = 0;
    for (final uid in ids) {
      final isLocal = uid == localUserId;
      final canAlloc = allocated < profile.maxVisibleTiles && (!isLocal || localVideoEnabled);
      final texId = canAlloc ? await webRtc.createRendererTexture(width: 320, height: 180) : null;
      if (texId != null) allocated++;
      built.add(
        SfuParticipantView(
          userId: uid,
          displayName: isLocal ? localDisplayName : uid,
          textureId: texId,
          isLocal: isLocal,
          cameraEnabled: !isLocal || localVideoEnabled,
        ),
      );
    }
    return sorter.sort(
      participants: built,
      activeSpeakerIds: activeSpeakerIds,
      pinnedUserId: pinnedUserId,
    );
  }

  Future<({List<SfuParticipantView> participants, ActiveScreenShareView? activeScreenShare})>
      _hydrateActiveProducers({
    required String roomId,
    required String localUserId,
    required List<SfuParticipantView> participants,
    required List<SfuActiveProducerDescriptor> activeProducers,
  }) async {
    if (activeProducers.isEmpty) {
      return (participants: participants, activeScreenShare: null);
    }
    final next = List<SfuParticipantView>.of(participants);
    ActiveScreenShareView? activeShare;
    for (final entry in activeProducers) {
      if (entry.userId == localUserId) continue;
      final consumerId = await transportSession.consumeProducer(
        gateway: gateway,
        roomId: roomId,
        producerId: entry.producerId,
        source: entry.source,
      );
      var idx = next.indexWhere((p) => p.userId == entry.userId);
      if (idx < 0 && next.length < kMaxSfuParticipants) {
        next.add(SfuParticipantView(userId: entry.userId, displayName: entry.userId));
        idx = next.length - 1;
      }
      if (idx < 0) continue;
      final cur = next[idx];
      if (entry.source == SfuTrackSource.audio) {
        next[idx] = cur.copyWith(audioConsumerId: consumerId);
      } else if (entry.source == SfuTrackSource.camera) {
        final texId = cur.textureId ?? await webRtc.createRendererTexture(width: 320, height: 180);
        next[idx] = cur.copyWith(
          producerId: entry.producerId,
          videoConsumerId: consumerId,
          cameraEnabled: true,
          textureId: texId,
          trackHealth: SfuTrackHealth.normal,
        );
      } else {
        next[idx] = cur.copyWith(screenShareProducerId: entry.producerId, isScreenSharing: true);
        final shareTex = await webRtc.createRendererTexture(width: 1280, height: 720);
        activeShare = ActiveScreenShareView(
          sharerUserId: entry.userId,
          sharerDisplayName: cur.displayName,
          sourceId: entry.producerId,
          producerId: entry.producerId,
          consumerId: consumerId,
          sourceTitle: entry.sourceTitle ?? 'Shared screen',
          textureId: shareTex,
        );
      }
    }
    return (participants: next, activeScreenShare: activeShare);
  }

  /// Toggles pin priority (`SET_LAYERS` spatial=2 for pinned tile, spatial=0 when unpinned).
  Future<GroupCallSessionState> applyPinToggle({
    required GroupCallSessionState current,
    required String userId,
  }) async {
    final unpinning = current.pinnedUserId == userId;
    final nextPinned = unpinning ? null : userId;
    final updated = <SfuParticipantView>[
      for (final p in current.participants)
        p.copyWith(isPinned: p.userId == nextPinned, spatialLayer: p.userId == nextPinned ? 2 : 0),
    ];
    final sorted = sorter.sort(
      participants: updated,
      activeSpeakerIds: current.activeSpeakerIds,
      pinnedUserId: nextPinned,
    );
    final target = sorted.where((p) => p.userId == userId).firstOrNull;
    if (current.roomId.isNotEmpty && isValidSfuUuid(target?.videoConsumerId)) {
      await sendControlBestEffort(
        roomId: current.roomId,
        action: 'SET_LAYERS',
        params: <String, Object?>{
          'consumer_id': target!.videoConsumerId,
          'spatial': unpinning ? 0 : 2,
          'temporal': unpinning ? 1 : 2,
        },
      );
    }
    return current.copyWith(
      participants: sorted,
      pinnedUserId: nextPinned,
      clearPinnedUser: unpinning,
      currentPage: 0,
    );
  }

  /// Pauses or resumes a remote participant's video stream (`PAUSE_CONSUMER`/`RESUME_CONSUMER`).
  Future<GroupCallSessionState?> applyRemoteVideoPauseToggle({
    required GroupCallSessionState current,
    required String userId,
  }) async {
    final target = current.participants.where((p) => p.userId == userId).firstOrNull;
    if (target == null || target.isLocal) return null;
    final nextPaused = !target.manualVideoPaused;
    if (nextPaused && target.textureId != null) {
      await webRtc.disposeRendererTexture(textureId: target.textureId!);
    }
    final nextTex = !nextPaused && target.cameraEnabled
        ? await webRtc.createRendererTexture(width: 320, height: 180)
        : null;
    if (current.roomId.isNotEmpty && isValidSfuUuid(target.videoConsumerId)) {
      await sendControlBestEffort(
        roomId: current.roomId,
        action: nextPaused ? 'PAUSE_CONSUMER' : 'RESUME_CONSUMER',
        params: <String, Object?>{'consumer_id': target.videoConsumerId},
      );
    }
    return current.copyWith(
      participants: <SfuParticipantView>[
        for (final p in current.participants)
          if (p.userId == userId)
            p.copyWith(
              manualVideoPaused: nextPaused,
              textureId: nextTex,
              clearTextureId: nextPaused,
            )
          else
            p,
      ],
    );
  }

  /// Applies viewport visibility/pause flags to participant views without touching `Audio-First`.
  List<SfuParticipantView> applyViewportPlan(
    List<SfuParticipantView> participants,
    SfuViewportPlan plan,
  ) {
    final visible = plan.visibleProducerIds.toSet();
    final paused = plan.pausedProducerIds.toSet();
    return <SfuParticipantView>[
      for (final p in participants)
        if (p.isLocal || p.isAudioFirst || p.producerId == null)
          p
        else if (paused.contains(p.producerId))
          p.copyWith(trackHealth: SfuTrackHealth.viewportPaused)
        else if (visible.contains(p.producerId))
          p.copyWith(trackHealth: SfuTrackHealth.normal)
        else
          p,
    ];
  }

  /// Ensures participants on the active visible page have native renderer textures allocated.
  static Future<List<SfuParticipantView>> allocateMissingVisibleTextures({
    required List<SfuParticipantView> participants,
    required SfuViewportProfile profile,
    required int currentPage,
    required bool isAppMinimized,
    required WebRtcMediaBridge webRtc,
  }) async {
    if (isAppMinimized || participants.isEmpty) return participants;
    final pageSize = profile.maxVisibleTiles;
    final totalPages = (participants.length + pageSize - 1) ~/ pageSize;
    final start = currentPage.clamp(0, totalPages - 1) * pageSize;
    final end = (start + pageSize).clamp(start, participants.length);
    var changed = false;
    final next = List<SfuParticipantView>.of(participants);
    for (var i = start; i < end; i++) {
      final p = next[i];
      if (p.textureId == null && p.cameraEnabled && !p.manualVideoPaused && !p.isAudioFirst) {
        final texId = await webRtc.createRendererTexture(width: 320, height: 180);
        if (texId != null) {
          next[i] = p.copyWith(textureId: texId);
          changed = true;
        }
      }
    }
    return changed ? next : participants;
  }

  /// Disposes all participant/stage textures, native WebRTC session, CallKit, and Android FGS.
  Future<void> disposeAllMediaResources({
    required GroupCallSessionState current,
    required String mediaId,
    required String reason,
  }) async {
    final textureIds = <int>[
      for (final p in current.participants)
        if (p.textureId != null) p.textureId!,
      if (current.activeScreenShare?.textureId != null) current.activeScreenShare!.textureId!,
    ];
    await webRtc.disposeRendererTextures(textureIds);
    if (mediaId.isNotEmpty) {
      await webRtc.disposeSession(callId: mediaId);
      await callKit.endCall(callId: mediaId, reason: reason);
      await androidCall.stopCallForegroundService(callId: mediaId);
    }
  }

  Future<void> sendControlBestEffort({
    required String roomId,
    required String action,
    required Map<String, Object?> params,
  }) async {
    if (roomId.isEmpty) return;
    try {
      await gateway.sfuSendControl(roomId: roomId, action: action, params: params);
    } on Object {
      // Non-fatal signaling fallback.
    }
  }
}
