import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/frb_sfu_call_gateway.dart';
import 'package:chat_client/features/call/group_call_event_handler.dart';
import 'package:chat_client/features/call/group_call_room_lifecycle.dart';
import 'package:chat_client/features/call/group_call_session_coordinator.dart';
import 'package:chat_client/features/call/group_call_timers.dart';
import 'package:chat_client/features/call/sfu_participant_sorter.dart';
import 'package:chat_client/features/call/sfu_viewport_debouncer.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_events.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Reactive Riverpod controller for SFU Group Calls (`3..=16`), Make-Before-Break P2P->SFU,
/// Viewport-Aware subscription (`250 ms` debounce), `RECONNECT_MEDIA`, and `PEER_KICKED` `< 3s`.
final groupCallControllerProvider = NotifierProvider<GroupCallController, GroupCallSessionState>(
  GroupCallController.new,
);

class GroupCallController extends Notifier<GroupCallSessionState> {
  final SfuParticipantSorter _sorter = SfuParticipantSorter();
  final GroupCallTimers _timers = GroupCallTimers();
  final Set<String> _kickedRooms = <String>{};
  final Set<String> _kickedConversations = <String>{};
  late SfuViewportDebouncer _viewportDebouncer;

  String get _localUserId => ref.read(authSessionProvider)?.user.id ?? 'local-user';
  String get _localDisplayName => ref.read(authSessionProvider)?.user.displayName ?? 'Bạn';
  String get _effectiveMediaId => state.roomId.isNotEmpty ? state.roomId : state.callId;

  GroupCallSessionCoordinator get _coordinator => GroupCallSessionCoordinator(
        gateway: ref.read(resolvedSfuCallGatewayProvider),
        webRtc: ref.read(webRtcMediaBridgeProvider),
        callKit: ref.read(callKitBridgeProvider),
        androidCall: ref.read(androidCallBridgeProvider),
        sorter: _sorter,
      );

  GroupCallRoomLifecycle get _lifecycle => GroupCallRoomLifecycle(
        gateway: ref.read(resolvedSfuCallGatewayProvider),
        webRtc: ref.read(webRtcMediaBridgeProvider),
        coordinator: _coordinator,
        timers: _timers,
        kickedRooms: _kickedRooms,
        kickedConversations: _kickedConversations,
        localUserId: _localUserId,
        localDisplayName: _localDisplayName,
        isMounted: () => ref.mounted,
        readState: () => state,
        writeState: (next) => state = next,
        readMediaId: () => _effectiveMediaId,
        onRoomActivated: () {
          _syncEmptyRoomTimer();
          _scheduleViewportSync();
        },
        onRollback: _rollbackUpgrade,
        onScheduleViewportSync: _scheduleViewportSync,
        cancelViewportSync: _viewportDebouncer.cancel,
      );

  @override
  GroupCallSessionState build() {
    _viewportDebouncer = SfuViewportDebouncer(onFlush: _flushViewportUpdate);
    final sfuSub = ref.watch(resolvedSfuCallGatewayProvider).watchSfuEvents().listen(
          (event) => unawaited(handleSfuEvent(event)),
        );
    ref.listen<AsyncValue<CoreEvent>>(coreEventsProvider, (_, next) {
      if (next case AsyncData<CoreEvent>(value: final ConversationRemovedEvent removed)) {
        if (state.isLiveSession && removed.conversationId == state.conversationId) {
          unawaited(
            _lifecycle.forceKickExit(roomId: state.roomId, conversationId: removed.conversationId),
          );
        }
      }
    });
    ref.onDispose(() {
      unawaited(sfuSub.cancel());
      _timers.cancelAll();
      _viewportDebouncer.dispose();
    });
    return GroupCallSessionState.idle();
  }

  /// Joins or starts an SFU group call (`3..=16`, enforcing `ROOM_CAPACITY_REACHED` & kick locks).
  Future<bool> joinOrStartGroupCall({
    required String conversationId,
    required String roomTitle,
    bool videoEnabled = true,
    SfuViewportProfile? initialProfile,
    List<SfuParticipantView> seedParticipants = const <SfuParticipantView>[],
  }) =>
      _lifecycle.joinOrStartGroupCall(
        conversationId: conversationId,
        roomTitle: roomTitle,
        videoEnabled: videoEnabled,
        initialProfile: initialProfile,
        seedParticipants: seedParticipants,
      );

  /// Initiates Make-Before-Break 1-1 P2P -> SFU upgrade (`US-026`) preserving P2P on rollback.
  Future<bool> upgradeFromP2p({
    required String p2pCallId,
    required String conversationId,
    required String roomTitle,
    required List<String> inviteUserIds,
    CallMediaControlsState? existingControls,
  }) =>
      _lifecycle.upgradeFromP2p(
        p2pCallId: p2pCallId,
        conversationId: conversationId,
        roomTitle: roomTitle,
        inviteUserIds: inviteUserIds,
        existingControls: existingControls,
      );

  void setViewportProfile(SfuViewportProfile profile) {
    if (state.viewportProfile == profile) return;
    state = state.copyWith(viewportProfile: profile);
    _scheduleViewportSync();
  }

  void setPage(int page) {
    final safePage = page.clamp(0, (state.totalPages - 1).clamp(0, 100));
    if (safePage == state.currentPage) return;
    state = state.copyWith(currentPage: safePage);
    _scheduleViewportSync();
  }

  void nextPage() => setPage(state.currentPage + 1);
  void previousPage() => setPage(state.currentPage - 1);

  void setAppMinimized(bool minimized) {
    if (state.isAppMinimized == minimized) return;
    state = state.copyWith(isAppMinimized: minimized);
    _scheduleViewportSync();
  }

  Future<void> togglePinParticipant(String userId) async {
    final nextState = await _coordinator.applyPinToggle(current: state, userId: userId);
    if (!ref.mounted) return;
    state = nextState;
    _scheduleViewportSync();
  }

  Future<void> toggleParticipantVideoPaused(String userId) async {
    final nextState =
        await _coordinator.applyRemoteVideoPauseToggle(current: state, userId: userId);
    if (!ref.mounted || nextState == null) return;
    state = nextState;
    _scheduleViewportSync();
  }

  Future<void> toggleMic() => _lifecycle.toggleMic();
  Future<void> toggleCamera() => _lifecycle.toggleCamera();
  Future<void> flipCamera() => _lifecycle.flipCamera();
  Future<void> cycleAudioRoute() => _lifecycle.cycleAudioRoute();

  void attachLocalScreenShare(ActiveScreenShareView share) {
    state = state.copyWith(
      activeScreenShare: share,
      localControls: state.localControls.copyWith(screenShareActive: true),
      clearBannerNotice: true,
    );
    _scheduleViewportSync();
  }

  void clearLocalScreenShare({String? noticeKey}) {
    if (state.activeScreenShare == null && !state.localControls.screenShareActive) return;
    state = state.copyWith(
      clearActiveScreenShare: true,
      localControls: state.localControls.copyWith(screenShareActive: false),
      bannerNoticeKey: noticeKey,
      clearBannerNotice: noticeKey == null,
    );
    _scheduleViewportSync();
  }

  Future<void> handleSfuEvent(SfuEventEnvelope event) async {
    final upperType = event.eventType.trim().toUpperCase();
    if (upperType == 'CALL_UPGRADE_TO_SFU') {
      await _handleInboundSfuUpgrade(event);
      return;
    }
    if (upperType == 'UPGRADE_REJECTED') {
      if (state.phase == GroupCallPhase.upgradingFromP2p) {
        _rollbackUpgrade(L10nKeys.resolve(L10nKeys.callGroupUpgradeFallbackP2p));
      }
      return;
    }
    final handler = GroupCallEventHandler(
      webRtc: ref.read(webRtcMediaBridgeProvider),
      sorter: _sorter,
    );
    final outcome = await handler.applyEvent(
      current: state,
      event: event,
      localUserId: _localUserId,
      isRoomKicked: _kickedRooms.contains(event.roomId),
    );
    if (!ref.mounted) return;
    if (outcome.triggerKick) {
      await _lifecycle.forceKickExit(roomId: state.roomId, conversationId: state.conversationId);
      return;
    }
    if (outcome.nextState != null) {
      state = outcome.nextState!;
      if (state.phase == GroupCallPhase.active) _timers.cancelReconnect();
      _syncEmptyRoomTimer();
    }
    if (outcome.reconnectJitterMs != null) {
      _scheduleReconnectNegotiation(outcome.reconnectJitterMs!);
    }
    if (outcome.scheduleViewport) _scheduleViewportSync();
  }

  Future<void> leaveCall() => _lifecycle.leaveCall();
  void dismissBannerNotice() => state = state.copyWith(clearBannerNotice: true);
  void clearUpgradeNotice() => state = state.copyWith(clearUpgradeNotice: true);

  void _scheduleViewportSync() {
    if (state.roomId.isEmpty || state.kickedFromRoom) return;
    final plan = _viewportDebouncer.schedule(
      roomId: state.roomId,
      profile: state.viewportProfile,
      requestedPage: state.currentPage,
      orderedParticipants: state.participants,
      isAppMinimized: state.isAppMinimized,
      activeScreenShare: state.activeScreenShare,
    );
    state = state.copyWith(
      currentPage: plan.currentPage,
      totalPages: plan.totalPages,
      participants: _coordinator.applyViewportPlan(state.participants, plan),
    );
  }

  Future<void> _flushViewportUpdate(SfuViewportPlan plan) async {
    if (!ref.mounted || state.kickedFromRoom || state.roomId != plan.roomId) return;
    try {
      await ref.read(resolvedSfuCallGatewayProvider).sfuUpdateViewport(
            roomId: plan.roomId,
            visibleProducerIds: plan.visibleProducerIds,
            isAppMinimized: plan.isAppMinimized,
          );
    } on Object {
      // Non-fatal; next viewport change retries cleanly.
    }
    final hydrated = await GroupCallSessionCoordinator.allocateMissingVisibleTextures(
      participants: state.participants,
      profile: state.viewportProfile,
      currentPage: plan.currentPage,
      isAppMinimized: plan.isAppMinimized,
      webRtc: ref.read(webRtcMediaBridgeProvider),
    );
    if (ref.mounted && !identical(hydrated, state.participants)) {
      state = state.copyWith(participants: hydrated);
    }
  }

  void _scheduleReconnectNegotiation(int jitterMs) {
    _timers.scheduleReconnect(
      jitterMs: jitterMs,
      onNegotiate: () {
        if (!ref.mounted || state.kickedFromRoom || state.roomId.isEmpty) return;
        unawaited(
          _coordinator.sendControlBestEffort(
            roomId: state.roomId,
            action: 'JOIN',
            params: const <String, Object?>{'reconnect': true},
          ),
        );
      },
      onDeadlineExceeded: () {
        if (!ref.mounted || state.phase != GroupCallPhase.reconnectingMedia) return;
        state = state.copyWith(
          errorMessage: L10nKeys.resolve(L10nKeys.errorServiceUnavailable),
          phase: GroupCallPhase.ended,
        );
      },
    );
  }

  void _rollbackUpgrade(String notice) {
    _timers.cancelUpgradeTimeout();
    state = state.copyWith(
      phase: GroupCallPhase.idle,
      upgradeState: SfuUpgradeState.rolledBack,
      upgradeFallbackNotice: notice,
    );
  }

  Future<void> _handleInboundSfuUpgrade(SfuEventEnvelope event) async {
    final roomId = event.roomId.trim();
    if (roomId.isEmpty ||
        _kickedRooms.contains(roomId) ||
        (state.roomId == roomId && state.isLiveSession)) {
      return;
    }
    final payload = event.payload;
    final endpoint = SfuPayloadReader.readString(
          payload,
          const <String>['sfu_signaling_endpoint', 'sfuEndpoint'],
        ) ??
        '';
    final token = SfuPayloadReader.readString(
          payload,
          const <String>['call_join_token', 'callJoinToken'],
        ) ??
        '';
    if (endpoint.isEmpty || token.isEmpty) return;
    final callId = SfuPayloadReader.readString(payload, const <String>['call_id', 'callId']) ?? '';
    final rawPeers = payload['participant_user_ids'];
    final peers = rawPeers is List
        ? <String>[
            for (final item in rawPeers)
              if (item != null && item.toString().trim().isNotEmpty) item.toString().trim(),
          ]
        : const <String>[];
    final joinInfo = SfuJoinInfo(
      callId: callId.isNotEmpty ? callId : roomId,
      roomId: roomId,
      sfuSignalingEndpoint: endpoint,
      callJoinToken: token,
      participantUserIds: peers,
      expiresInSecs: (payload['expires_in_secs'] as num?)?.toInt() ?? 300,
      canPublish: payload['can_publish'] as bool? ?? true,
      canScreenShare: payload['can_screen_share'] as bool? ?? true,
    );
    await _lifecycle.activateInboundSfuUpgrade(
      joinInfo: joinInfo,
      conversationId: state.conversationId.isNotEmpty ? state.conversationId : joinInfo.callId,
      roomTitle: state.roomTitle,
    );
  }

  void _syncEmptyRoomTimer() {
    final shouldRun = state.phase == GroupCallPhase.active && state.participants.length <= 1;
    if (shouldRun && state.emptyRoomCountdownSecs == null) {
      state = state.copyWith(emptyRoomCountdownSecs: kEmptyRoomTimeoutSecs);
    }
    _timers.syncEmptyRoomCountdown(
      shouldRun: shouldRun,
      onTick: () {
        if (!ref.mounted || state.phase != GroupCallPhase.active || state.participants.length > 1) {
          _timers.cancelEmptyRoom();
          return;
        }
        final remaining = (state.emptyRoomCountdownSecs ?? 1) - 1;
        if (remaining <= 0) {
          _timers.cancelEmptyRoom();
          unawaited(leaveCall());
        } else {
          state = state.copyWith(emptyRoomCountdownSecs: remaining);
        }
      },
    );
  }
}
