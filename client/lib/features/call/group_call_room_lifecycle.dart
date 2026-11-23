import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/features/call/group_call_session_coordinator.dart';
import 'package:chat_client/features/call/group_call_timers.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';

/// Lifecycle & local media action delegate for [GroupCallController] keeping files `<= 400` lines.
class GroupCallRoomLifecycle {
  const GroupCallRoomLifecycle({
    required this.gateway,
    required this.webRtc,
    required this.coordinator,
    required this.timers,
    required this.kickedRooms,
    required this.kickedConversations,
    required this.localUserId,
    required this.localDisplayName,
    required this.isMounted,
    required this.readState,
    required this.writeState,
    required this.readMediaId,
    required this.onRoomActivated,
    required this.onRollback,
    required this.onScheduleViewportSync,
    required this.cancelViewportSync,
  });

  final SfuCallGateway gateway;
  final WebRtcMediaBridge webRtc;
  final GroupCallSessionCoordinator coordinator;
  final GroupCallTimers timers;
  final Set<String> kickedRooms;
  final Set<String> kickedConversations;
  final String localUserId;
  final String localDisplayName;
  final bool Function() isMounted;
  final GroupCallSessionState Function() readState;
  final void Function(GroupCallSessionState) writeState;
  final String Function() readMediaId;
  final void Function() onRoomActivated;
  final void Function(String notice) onRollback;
  final void Function() onScheduleViewportSync;
  final void Function() cancelViewportSync;

  /// Joins or starts an SFU group call (`3..=16`, enforcing `ROOM_CAPACITY_REACHED` & kick locks).
  Future<bool> joinOrStartGroupCall({
    required String conversationId,
    required String roomTitle,
    bool videoEnabled = true,
    SfuViewportProfile? initialProfile,
    List<SfuParticipantView> seedParticipants = const <SfuParticipantView>[],
  }) async {
    if (kickedConversations.contains(conversationId)) {
      writeState(
        readState().copyWith(
          phase: GroupCallPhase.kicked,
          kickedFromRoom: true,
          errorMessage: L10nKeys.resolve(L10nKeys.callGroupPeerKickedNotice),
        ),
      );
      return false;
    }
    final current = readState();
    if (current.phase == GroupCallPhase.joining) return false;
    final profile = initialProfile ?? current.viewportProfile;
    writeState(
      GroupCallSessionState(
        callId: conversationId,
        roomId: '',
        conversationId: conversationId,
        roomTitle: roomTitle,
        phase: GroupCallPhase.joining,
        viewportProfile: profile,
        localControls: CallMediaControlsState(cameraEnabled: videoEnabled),
        startedAtMs: DateTime.now().millisecondsSinceEpoch,
      ),
    );
    try {
      final joinInfo = await gateway.joinGroupCall(
        conversationId: conversationId,
        videoEnabled: videoEnabled,
      );
      if (!isMounted()) return false;
      if (kickedRooms.contains(joinInfo.roomId) || kickedConversations.contains(conversationId)) {
        await forceKickExit(roomId: joinInfo.roomId, conversationId: conversationId);
        return false;
      }
      if (joinInfo.participantUserIds.length > kMaxSfuParticipants) {
        writeState(
          readState().copyWith(
            phase: GroupCallPhase.ended,
            errorMessage: L10nKeys.resolve(L10nKeys.errorRoomCapacityReached),
          ),
        );
        return false;
      }
      await activateSfuRoom(
        joinInfo: joinInfo,
        conversationId: conversationId,
        roomTitle: roomTitle,
        videoEnabled: videoEnabled,
        profile: profile,
        seedParticipants: seedParticipants,
      );
      return true;
    } on Object catch (error) {
      if (!isMounted()) return false;
      writeState(
        readState().copyWith(
          phase: GroupCallPhase.ended,
          errorMessage: resolveCoreErrorMessage(error),
        ),
      );
      return false;
    }
  }

  /// Initiates Make-Before-Break 1-1 P2P -> SFU upgrade (`US-026`) preserving P2P on rollback.
  Future<bool> upgradeFromP2p({
    required String p2pCallId,
    required String conversationId,
    required String roomTitle,
    required List<String> inviteUserIds,
    CallMediaControlsState? existingControls,
  }) async {
    final cleaned = <String>{
      for (final id in inviteUserIds)
        if (id.trim().isNotEmpty) id.trim(),
    }.toList();
    if (cleaned.isEmpty) return false;
    if (cleaned.length + 2 > kMaxSfuParticipants) {
      onRollback(L10nKeys.resolve(L10nKeys.errorRoomCapacityReached));
      return false;
    }
    final current = readState();
    writeState(
      current.copyWith(
        callId: p2pCallId,
        conversationId: conversationId,
        roomTitle: roomTitle,
        phase: GroupCallPhase.upgradingFromP2p,
        upgradeState: SfuUpgradeState.awaitingAccept,
        localControls: existingControls ?? current.localControls,
        clearUpgradeNotice: true,
        clearError: true,
      ),
    );
    timers.startUpgradeTimeout(
      () => onRollback(L10nKeys.resolve(L10nKeys.callGroupUpgradeFallbackP2p)),
    );
    try {
      final joinInfo = await gateway.callUpgradeToSfu(callId: p2pCallId, inviteUserIds: cleaned);
      if (!isMounted()) return false;
      timers.cancelUpgradeTimeout();
      final upgradingState = readState().copyWith(upgradeState: SfuUpgradeState.upgrading);
      writeState(upgradingState);
      await activateSfuRoom(
        joinInfo: joinInfo,
        conversationId: conversationId,
        roomTitle: roomTitle,
        videoEnabled: upgradingState.localControls.cameraEnabled,
        profile: upgradingState.viewportProfile,
      );
      await webRtc.rebindSession(fromCallId: p2pCallId, toCallId: joinInfo.roomId);
      return true;
    } on CoreError catch (error) {
      if (!isMounted()) return false;
      onRollback(
        error.code == CoreErrorCode.roomCapacityReached
            ? L10nKeys.resolve(L10nKeys.errorRoomCapacityReached)
            : L10nKeys.resolve(L10nKeys.callGroupUpgradeFallbackP2p),
      );
      return false;
    } on Object {
      if (!isMounted()) return false;
      onRollback(L10nKeys.resolve(L10nKeys.callGroupUpgradeFallbackP2p));
      return false;
    }
  }

  /// Activates the SFU room after `joinGroupCall` or `callUpgradeToSfu`.
  Future<void> activateSfuRoom({
    required SfuJoinInfo joinInfo,
    required String conversationId,
    required String roomTitle,
    required bool videoEnabled,
    required SfuViewportProfile profile,
    List<SfuParticipantView> seedParticipants = const <SfuParticipantView>[],
  }) async {
    final current = readState();
    final activated = await coordinator.activateRoom(
      joinInfo: joinInfo,
      localUserId: localUserId,
      localDisplayName: localDisplayName,
      localVideoEnabled: videoEnabled,
      profile: profile,
      isAppMinimized: current.isAppMinimized,
      activeSpeakerIds: current.activeSpeakerIds,
      pinnedUserId: current.pinnedUserId,
      seedParticipants: seedParticipants,
    );
    if (!isMounted()) return;
    writeState(
      readState().copyWith(
        callId: joinInfo.callId,
        roomId: joinInfo.roomId,
        conversationId: conversationId,
        roomTitle: roomTitle,
        phase: GroupCallPhase.active,
        upgradeState: SfuUpgradeState.none,
        participants: activated.participants,
        currentPage: activated.plan.currentPage,
        totalPages: activated.plan.totalPages,
        connectedAtMs: DateTime.now().millisecondsSinceEpoch,
        clearError: true,
      ),
    );
    onRoomActivated();
  }

  /// Joins an SFU room pushed via `CALL_UPGRADE_TO_SFU` on Peer B or C (`Make-Before-Break`).
  Future<void> activateInboundSfuUpgrade({
    required SfuJoinInfo joinInfo,
    required String conversationId,
    required String roomTitle,
  }) async {
    final current = readState();
    await activateSfuRoom(
      joinInfo: joinInfo,
      conversationId: conversationId,
      roomTitle: roomTitle.isNotEmpty ? roomTitle : current.roomTitle,
      videoEnabled: current.localControls.cameraEnabled,
      profile: current.viewportProfile,
    );
    if (joinInfo.callId.isNotEmpty && joinInfo.callId != joinInfo.roomId) {
      await webRtc.rebindSession(fromCallId: joinInfo.callId, toCallId: joinInfo.roomId);
    }
  }

  Future<void> toggleMic() async {
    final current = readState();
    if (!current.isLiveSession) return;
    final muted = !current.localControls.micMuted;
    await webRtc.setMicMuted(callId: readMediaId(), muted: muted);
    if (!isMounted()) return;
    final latest = readState();
    writeState(latest.copyWith(localControls: latest.localControls.copyWith(micMuted: muted)));
  }

  Future<void> toggleCamera() async {
    final current = readState();
    if (!current.isLiveSession) return;
    final enabled = !current.localControls.cameraEnabled;
    await webRtc.setCameraEnabled(callId: readMediaId(), enabled: enabled);
    if (!isMounted()) return;
    final latest = readState();
    writeState(
      latest.copyWith(
        localControls: latest.localControls.copyWith(cameraEnabled: enabled),
        participants: <SfuParticipantView>[
          for (final p in latest.participants)
            if (p.isLocal) p.copyWith(cameraEnabled: enabled) else p,
        ],
      ),
    );
  }

  Future<void> flipCamera() async {
    final current = readState();
    if (!current.isLiveSession) return;
    await webRtc.switchCamera(callId: readMediaId());
    if (!isMounted()) return;
    final latest = readState();
    writeState(
      latest.copyWith(
        localControls: latest.localControls.copyWith(
          isFrontCamera: !latest.localControls.isFrontCamera,
        ),
      ),
    );
  }

  Future<void> cycleAudioRoute() async {
    final current = readState();
    if (!current.isLiveSession) return;
    final next = switch (current.localControls.audioRoute) {
      CallAudioRoute.earpiece => CallAudioRoute.speaker,
      CallAudioRoute.speaker => CallAudioRoute.bluetooth,
      CallAudioRoute.bluetooth => CallAudioRoute.earpiece,
    };
    await webRtc.setAudioRoute(callId: readMediaId(), route: next.name);
    if (!isMounted()) return;
    final latest = readState();
    writeState(latest.copyWith(localControls: latest.localControls.copyWith(audioRoute: next)));
  }

  Future<void> leaveCall() async {
    timers.cancelAll();
    cancelViewportSync();
    final current = readState();
    if (current.roomId.isNotEmpty) {
      try {
        await gateway.leaveGroupCall(roomId: current.roomId).timeout(const Duration(seconds: 2));
      } on Object {
        // Best-effort leave notification; always complete local cleanup.
      }
    }
    await coordinator.disposeAllMediaResources(
      current: current,
      mediaId: readMediaId(),
      reason: 'NORMAL',
    );
    if (!isMounted()) return;
    writeState(
      readState().copyWith(
        phase: GroupCallPhase.ended,
        clearActiveScreenShare: true,
        clearEmptyRoomCountdown: true,
        clearBannerNotice: true,
      ),
    );
  }

  Future<void> forceKickExit({required String roomId, required String conversationId}) async {
    timers.cancelAll();
    cancelViewportSync();
    if (roomId.isNotEmpty) kickedRooms.add(roomId);
    if (conversationId.isNotEmpty) kickedConversations.add(conversationId);
    final kickedState = readState().copyWith(
      phase: GroupCallPhase.kicked,
      kickedFromRoom: true,
      bannerNoticeKey: L10nKeys.callGroupPeerKickedNotice,
      errorMessage: L10nKeys.resolve(L10nKeys.callGroupPeerKickedNotice),
      clearActiveScreenShare: true,
    );
    writeState(kickedState);
    await coordinator
        .disposeAllMediaResources(
          current: kickedState,
          mediaId: readMediaId(),
          reason: 'PEER_KICKED',
        )
        .timeout(const Duration(milliseconds: 1800), onTimeout: () {});
    if (roomId.isNotEmpty) {
      unawaited(
        gateway
            .leaveGroupCall(roomId: roomId)
            .timeout(const Duration(seconds: 1))
            .catchError((Object _) {}),
      );
    }
  }
}
