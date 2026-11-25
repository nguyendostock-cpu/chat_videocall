import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/features/call/sfu_media_transport_session.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';

/// Delegate handling local audio/video toggles, SFU screen-share `PRODUCE`/cleanup,
/// and non-destructive active-room member invites for [GroupCallController].
class GroupCallLocalMediaActions {
  const GroupCallLocalMediaActions({
    required this.gateway,
    required this.webRtc,
    required this.callSdk,
    required this.coreSdk,
    required this.transportSession,
    required this.isMounted,
    required this.readState,
    required this.writeState,
    required this.readMediaId,
    required this.onScheduleViewportSync,
  });

  final SfuCallGateway gateway;
  final WebRtcMediaBridge webRtc;
  final ChatCallSdk callSdk;
  final ChatCoreSdk coreSdk;
  final SfuMediaTransportSession transportSession;
  final bool Function() isMounted;
  final GroupCallSessionState Function() readState;
  final void Function(GroupCallSessionState) writeState;
  final String Function() readMediaId;
  final void Function() onScheduleViewportSync;

  Future<void> toggleMic() async {
    final current = readState();
    if (!current.isLiveSession) return;
    final muted = !current.localControls.micMuted;
    await webRtc.setMicMuted(callId: readMediaId(), muted: muted);
    if (!isMounted()) return;
    final latest = readState();
    writeState(
      latest.copyWith(
        localControls: latest.localControls.copyWith(micMuted: muted),
        participants: <SfuParticipantView>[
          for (final p in latest.participants)
            if (p.isLocal) p.copyWith(isMuted: muted) else p,
        ],
      ),
    );
  }

  Future<void> toggleCamera() async {
    final current = readState();
    if (!current.isLiveSession) return;
    final enabled = !current.localControls.cameraEnabled;
    await webRtc.setCameraEnabled(callId: readMediaId(), enabled: enabled);
    if (!isMounted()) return;
    if (!enabled && current.roomId.isNotEmpty) {
      final localParticipant = current.participants.where((p) => p.isLocal).firstOrNull;
      final camProducerId =
          transportSession.takeLocalCameraProducerId() ?? localParticipant?.producerId;
      if (camProducerId != null && camProducerId.isNotEmpty) {
        await _closeProducerBestEffort(roomId: current.roomId, producerId: camProducerId);
      }
    }
    if (!isMounted()) return;
    final latest = readState();
    writeState(
      latest.copyWith(
        localControls: latest.localControls.copyWith(cameraEnabled: enabled),
        participants: <SfuParticipantView>[
          for (final p in latest.participants)
            if (p.isLocal) p.copyWith(cameraEnabled: enabled, clearProducerId: !enabled) else p,
        ],
      ),
    );
  }

  Future<void> flipCamera() async {
    if (!readState().isLiveSession) return;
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

  /// Attaches local screen share and publishes `PRODUCE(kind: "video", source_kind: "screen_share")`.
  Future<void> attachLocalScreenShare(ActiveScreenShareView share) async {
    final current = readState();
    writeState(
      current.copyWith(
        activeScreenShare: share,
        localControls: current.localControls.copyWith(screenShareActive: true),
        participants: _updateLocalSharing(current.participants, isSharing: true),
        clearBannerNotice: true,
      ),
    );
    onScheduleViewportSync();
    final latest = readState();
    if (latest.phase != GroupCallPhase.active || latest.roomId.isEmpty) return;
    final roomId = latest.roomId;
    final producerId = await transportSession.produceScreenShare(
      gateway: gateway,
      roomId: roomId,
    );
    if (!isMounted()) return;
    final after = readState();
    if (after.roomId != roomId || after.activeScreenShare?.isLocal != true) return;
    if (producerId != null) {
      writeState(
        after.copyWith(
          activeScreenShare: after.activeScreenShare!.copyWith(producerId: producerId),
          participants: _updateLocalSharing(
            after.participants,
            isSharing: true,
            producerId: producerId,
          ),
        ),
      );
    }
    await _syncSfuScreenShareMediaState(roomId: roomId, active: true);
  }

  /// Clears local screen share, closes SFU producer (`CLOSE_PRODUCER`), and syncs stop state.
  Future<void> clearLocalScreenShare({String? noticeKey}) async {
    final current = readState();
    final trackedProducerId = transportSession.takeLocalScreenShareProducerId();
    final producerId = trackedProducerId ?? current.activeScreenShare?.producerId;
    if (trackedProducerId == null &&
        current.activeScreenShare == null &&
        !current.localControls.screenShareActive) {
      return;
    }
    final roomId = current.roomId;
    writeState(
      current.copyWith(
        clearActiveScreenShare: true,
        localControls: current.localControls.copyWith(screenShareActive: false),
        participants: _updateLocalSharing(
          current.participants,
          isSharing: false,
          clearProducerId: true,
        ),
        bannerNoticeKey: noticeKey,
        clearBannerNotice: noticeKey == null,
      ),
    );
    onScheduleViewportSync();
    if (roomId.isNotEmpty && producerId != null && producerId.isNotEmpty) {
      await _closeProducerBestEffort(roomId: roomId, producerId: producerId);
    }
    if (roomId.isNotEmpty) {
      await _syncSfuScreenShareMediaState(roomId: roomId, active: false);
    }
  }

  Future<void> _closeProducerBestEffort({
    required String roomId,
    required String producerId,
  }) async {
    try {
      await gateway.closeProducer(roomId: roomId, producerId: producerId);
    } on Object {
      // Best-effort CLOSE_PRODUCER; never interrupt call teardown/local toggle on transient error.
    }
  }

  /// Invites members into an already-active SFU group call without tearing down the room.
  Future<bool> inviteToActiveGroupCall({
    required String conversationId,
    required List<String> inviteUserIds,
  }) async {
    final current = readState();
    if (current.phase != GroupCallPhase.active &&
        current.phase != GroupCallPhase.reconnectingMedia) {
      return false;
    }
    final existing = current.participants.map((p) => p.userId).toSet();
    final cleaned = <String>{
      for (final id in inviteUserIds)
        if (id.trim().isNotEmpty && !existing.contains(id.trim())) id.trim(),
    }.toList();
    if (cleaned.isEmpty) return false;
    if (current.participants.length + cleaned.length > kMaxSfuParticipants) {
      writeState(current.copyWith(bannerNoticeKey: L10nKeys.errorRoomCapacityReached));
      return false;
    }
    if (conversationId.isNotEmpty) {
      try {
        await coreSdk.addConversationMembers(conversationId: conversationId, userIds: cleaned);
      } on Object {
        // Non-fatal: users may already be members; never disturb the active SFU session.
      }
    }
    return true;
  }

  List<SfuParticipantView> _updateLocalSharing(
    List<SfuParticipantView> participants, {
    required bool isSharing,
    String? producerId,
    bool clearProducerId = false,
  }) =>
      <SfuParticipantView>[
        for (final p in participants)
          if (p.isLocal)
            p.copyWith(
              isScreenSharing: isSharing,
              screenShareProducerId: producerId,
              clearScreenShareProducerId: clearProducerId,
            )
          else
            p,
      ];

  Future<void> _syncSfuScreenShareMediaState({required String roomId, required bool active}) async {
    if (callSdk is UnimplementedChatCallSdk) return;
    final current = readState();
    try {
      await callSdk.callUpdateMediaState(
        callId: roomId,
        state: CallMediaStateDto(
          micMuted: current.localControls.micMuted,
          cameraEnabled: current.localControls.cameraEnabled,
          screenShareActive: active,
          audioFirstFallbackActive: current.localSelfAudioFirst,
        ),
      );
    } on Object {
      // Best-effort synchronization with core-sdk ScreenShareStateMachine.
    }
  }
}
