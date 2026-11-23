import 'dart:async';

import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/call/screen_share_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/screen_share_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockSfuCallGateway extends Mock implements SfuCallGateway {}

class _MockWebRtcMediaBridge extends Mock implements WebRtcMediaBridge {}

class _MockCallKitBridge extends Mock implements CallKitBridge {}

class _MockAndroidCallBridge extends Mock implements AndroidCallBridge {}

class _MockScreenShareBridge extends Mock implements ScreenShareBridge {}

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

void main() {
  late _MockSfuCallGateway gateway;
  late _MockWebRtcMediaBridge webRtc;
  late _MockCallKitBridge callKit;
  late _MockAndroidCallBridge androidCall;
  late _MockScreenShareBridge screenShareBridge;
  late _MockChatCoreSdk coreSdk;
  late StreamController<SfuEventEnvelope> sfuEvents;
  late StreamController<CoreEvent> coreEvents;
  late StreamController<ScreenShareNativeEvent> shareEvents;

  setUp(() {
    gateway = _MockSfuCallGateway();
    webRtc = _MockWebRtcMediaBridge();
    callKit = _MockCallKitBridge();
    androidCall = _MockAndroidCallBridge();
    screenShareBridge = _MockScreenShareBridge();
    coreSdk = _MockChatCoreSdk();
    sfuEvents = StreamController<SfuEventEnvelope>.broadcast();
    coreEvents = StreamController<CoreEvent>.broadcast();
    shareEvents = StreamController<ScreenShareNativeEvent>.broadcast();

    when(gateway.watchSfuEvents).thenAnswer((_) => sfuEvents.stream);
    when(() => coreSdk.events).thenAnswer((_) => coreEvents.stream);
    when(() => screenShareBridge.events).thenAnswer((_) => shareEvents.stream);
    when(() => screenShareBridge.targetPlatform).thenReturn(TargetPlatform.windows);
    var nextTex = 10;
    when(
      () => webRtc.createRendererTexture(width: any(named: 'width'), height: any(named: 'height')),
    ).thenAnswer((_) async => nextTex++);
    when(() => webRtc.disposeRendererTexture(textureId: any(named: 'textureId')))
        .thenAnswer((_) async => true);
    when(() => webRtc.disposeRendererTextures(any())).thenAnswer((_) async {});
    when(() => webRtc.disposeSession(callId: any(named: 'callId'))).thenAnswer((_) async {});
    when(
      () => webRtc.rebindSession(
        fromCallId: any(named: 'fromCallId'),
        toCallId: any(named: 'toCallId'),
      ),
    ).thenAnswer((_) async => true);
    when(() => callKit.endCall(callId: any(named: 'callId'), reason: any(named: 'reason')))
        .thenAnswer((_) async {});
    when(() => androidCall.stopCallForegroundService(callId: any(named: 'callId')))
        .thenAnswer((_) async {});
    when(
      () => gateway.sfuSendControl(
        roomId: any(named: 'roomId'),
        action: any(named: 'action'),
        params: any(named: 'params'),
      ),
    ).thenAnswer((_) async => '{}');
    when(
      () => gateway.sfuUpdateViewport(
        roomId: any(named: 'roomId'),
        visibleProducerIds: any(named: 'visibleProducerIds'),
        isAppMinimized: any(named: 'isAppMinimized'),
      ),
    ).thenAnswer((_) async {});
    when(() => gateway.leaveGroupCall(roomId: any(named: 'roomId'))).thenAnswer((_) async {});
  });

  tearDown(() async {
    await sfuEvents.close();
    await coreEvents.close();
    await shareEvents.close();
  });

  ProviderContainer createContainer({bool? isWayland}) {
    const session = AuthSessionDto(
      user: UserProfileDto(id: 'u-local', username: 'local', displayName: 'Local User'),
      deviceId: 'dev-1',
    );
    final container = ProviderContainer(
      overrides: [
        sfuCallGatewayProvider.overrideWithValue(gateway),
        webRtcMediaBridgeProvider.overrideWithValue(webRtc),
        callKitBridgeProvider.overrideWithValue(callKit),
        androidCallBridgeProvider.overrideWithValue(androidCall),
        screenShareBridgeProvider.overrideWithValue(screenShareBridge),
        chatCoreSdkProvider.overrideWithValue(coreSdk),
        initialAuthSessionProvider.overrideWithValue(session),
        if (isWayland != null) screenShareWaylandOverrideProvider.overrideWithValue(isWayland),
      ],
    );
    addTearDown(container.dispose);
    return container;
  }

  group('GroupCallController SFU lifecycle, MBB, Audio-First, Reconnect & Kick', () {
    test(
        'should join SFU, promote top-4 Active Speakers, isolate Audio-First & recover RECONNECT_MEDIA',
        () async {
      // Arrange
      when(() => gateway.joinGroupCall(conversationId: 'conv-g1', videoEnabled: true)).thenAnswer(
        (_) async => const SfuJoinInfo(
          callId: 'call-g1',
          roomId: 'room-g1',
          sfuSignalingEndpoint: 'wss://sfu.local',
          callJoinToken: 'jwt-token',
          participantUserIds: <String>['u-1', 'u-2', 'u-3', 'u-4', 'u-5'],
        ),
      );
      final container = createContainer();
      final sub = container.listen(groupCallControllerProvider, (_, __) {});
      addTearDown(sub.close);

      // Act 1: Join group call
      final joined =
          await container.read(groupCallControllerProvider.notifier).joinOrStartGroupCall(
                conversationId: 'conv-g1',
                roomTitle: 'Backend Team',
              );
      expect(joined, isTrue);
      expect(container.read(groupCallControllerProvider).phase, GroupCallPhase.active);
      expect(container.read(groupCallControllerProvider).participants, hasLength(6));

      // Act 2: ACTIVE_SPEAKERS promotes u-5 & u-4
      sfuEvents.add(
        const SfuEventEnvelope(
          roomId: 'room-g1',
          eventType: 'ACTIVE_SPEAKERS',
          payload: <String, Object?>{
            'speaker_ids': <String>['u-5', 'u-4'],
          },
        ),
      );
      await Future<void>.delayed(Duration.zero);
      final ordered = container.read(groupCallControllerProvider).participants;
      expect(ordered[0].userId, 'u-5');
      expect(ordered[0].isActiveSpeaker, isTrue);
      expect(ordered[1].userId, 'u-4');

      // Act 3: Per-stream Audio-First degrades ONLY u-3, keeping u-5 video intact
      sfuEvents.add(
        const SfuEventEnvelope(
          roomId: 'room-g1',
          eventType: 'AUDIO_FIRST_FALLBACK',
          peerUserId: 'u-3',
          payload: <String, Object?>{'audio_first_fallback_active': true},
        ),
      );
      await Future<void>.delayed(Duration.zero);
      final stateAfterAudioFirst = container.read(groupCallControllerProvider);
      expect(
        stateAfterAudioFirst.participants.firstWhere((p) => p.userId == 'u-3').isAudioFirst,
        isTrue,
      );
      expect(
        stateAfterAudioFirst.participants.firstWhere((p) => p.userId == 'u-5').hasRenderableVideo,
        isTrue,
      );

      // Act 4: RECONNECT_MEDIA stays in call, then MEDIA_READY restores active
      sfuEvents.add(
        const SfuEventEnvelope(
          roomId: 'room-g1',
          eventType: 'RECONNECT_MEDIA',
          payload: <String, Object?>{'jitter_ms': 10, 'reason': 'SFU_WORKER_RESTART'},
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(groupCallControllerProvider).phase, GroupCallPhase.reconnectingMedia);

      sfuEvents.add(const SfuEventEnvelope(roomId: 'room-g1', eventType: 'MEDIA_READY'));
      await Future<void>.delayed(Duration.zero);
      expect(container.read(groupCallControllerProvider).phase, GroupCallPhase.active);
    });

    test('should handle ROOM_CAPACITY_REACHED and rollback Make-Before-Break P2P->SFU safely',
        () async {
      // Arrange
      when(() => gateway.joinGroupCall(conversationId: 'conv-full', videoEnabled: true)).thenThrow(
        const CoreError(
          code: CoreErrorCode.roomCapacityReached,
          isRetryable: false,
          userHintKey: L10nKeys.errorRoomCapacityReached,
        ),
      );
      when(() => gateway.callUpgradeToSfu(callId: 'p2p-1', inviteUserIds: <String>['u-3']))
          .thenThrow(
        const CoreError(
          code: CoreErrorCode.roomCapacityReached,
          isRetryable: false,
          userHintKey: L10nKeys.errorRoomCapacityReached,
        ),
      );
      final container = createContainer();

      // Act 1: 17th user blocked
      final joined =
          await container.read(groupCallControllerProvider.notifier).joinOrStartGroupCall(
                conversationId: 'conv-full',
                roomTitle: 'Full Room',
              );
      expect(joined, isFalse);
      expect(container.read(groupCallControllerProvider).isCapacityBlocked, isTrue);

      // Act 2: Make-Before-Break rollback keeps P2P session intact (never disposes p2p-1)
      final upgraded = await container.read(groupCallControllerProvider.notifier).upgradeFromP2p(
        p2pCallId: 'p2p-1',
        conversationId: 'conv-1',
        roomTitle: '1-1 Call',
        inviteUserIds: <String>['u-3'],
      );
      expect(upgraded, isFalse);
      expect(
        container.read(groupCallControllerProvider).upgradeState,
        SfuUpgradeState.rolledBack,
      );
      verifyNever(() => webRtc.disposeSession(callId: 'p2p-1'));
    });

    test(
        'should evict on PEER_KICKED, lock reconnect, and auto-revoke closed share without dropping call',
        () async {
      // Arrange
      when(() => gateway.joinGroupCall(conversationId: 'conv-kick', videoEnabled: true)).thenAnswer(
        (_) async => const SfuJoinInfo(
          callId: 'call-kick',
          roomId: 'room-kick',
          sfuSignalingEndpoint: 'wss://sfu.local',
          callJoinToken: 'jwt',
          participantUserIds: <String>['u-peer1', 'u-peer2'],
        ),
      );
      when(
        () => screenShareBridge.stopScreenShare(
          sourceId: any(named: 'sourceId'),
          textureId: any(named: 'textureId'),
        ),
      ).thenAnswer((_) async => true);
      when(
        () => screenShareBridge.startScreenShare(
          sourceId: any(named: 'sourceId'),
          callId: any(named: 'callId'),
          roomId: any(named: 'roomId'),
          targetFps: any(named: 'targetFps'),
          targetBitrateKbps: any(named: 'targetBitrateKbps'),
        ),
      ).thenAnswer(
        (_) async => const ScreenShareStartResult(
          sourceId: 'win-ide',
          title: 'VS Code',
          textureId: 88,
        ),
      );
      final container = createContainer();
      final subGroup = container.listen(groupCallControllerProvider, (_, __) {});
      final subShare = container.listen(screenShareControllerProvider, (_, __) {});
      addTearDown(subGroup.close);
      addTearDown(subShare.close);

      await container.read(groupCallControllerProvider.notifier).joinOrStartGroupCall(
            conversationId: 'conv-kick',
            roomTitle: 'Kick Room',
          );
      await container.read(screenShareControllerProvider.notifier).startCapture(
            sourceId: 'win-ide',
            sourceTitle: 'VS Code',
          );
      expect(container.read(groupCallControllerProvider).activeScreenShare?.sourceId, 'win-ide');

      // Act 1: Shared window closed -> stage closes, group call stays ACTIVE!
      shareEvents.add(
        const ScreenShareNativeEvent(
          kind: ScreenShareNativeEventKind.stopped,
          sourceId: 'win-ide',
          textureId: 88,
          reason: 'source_closed',
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(screenShareControllerProvider).isSharing, isFalse);
      expect(container.read(groupCallControllerProvider).activeScreenShare, isNull);
      expect(container.read(groupCallControllerProvider).phase, GroupCallPhase.active);

      // Act 2: PEER_KICKED -> immediate kicked state, cleanup, and reconnect lock
      sfuEvents.add(
        const SfuEventEnvelope(
          roomId: 'room-kick',
          eventType: 'PEER_KICKED',
          peerUserId: 'u-local',
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(groupCallControllerProvider).phase, GroupCallPhase.kicked);
      expect(container.read(groupCallControllerProvider).kickedFromRoom, isTrue);

      final retryOk =
          await container.read(groupCallControllerProvider.notifier).joinOrStartGroupCall(
                conversationId: 'conv-kick',
                roomTitle: 'Kick Room',
              );
      expect(retryOk, isFalse);
    });

    test('ScreenShareController handles macOS TCC block, Wayland Cancel & Portal missing',
        () async {
      // Arrange macOS TCC denied
      when(() => screenShareBridge.targetPlatform).thenReturn(TargetPlatform.macOS);
      when(() => screenShareBridge.preflightPermission()).thenAnswer(
        (_) async => const ScreenSharePreflightResult(
          granted: false,
          requiresRestart: true,
          errorCode: 'MACOS_TCC_DENIED',
        ),
      );
      final macContainer = createContainer();
      final macSub = macContainer.listen(screenShareControllerProvider, (_, __) {});
      addTearDown(macSub.close);

      final macStatus =
          await macContainer.read(screenShareControllerProvider.notifier).beginScreenShareFlow();
      expect(macStatus, ScreenShareUiStatus.preflightBlockedMacos);
      expect(macContainer.read(screenShareControllerProvider).requiresRestart, isTrue);

      // Arrange Linux Wayland Cancel & Portal Missing
      when(() => screenShareBridge.targetPlatform).thenReturn(TargetPlatform.linux);
      when(
        () => screenShareBridge.startScreenShare(
          sourceId: any(named: 'sourceId'),
          callId: any(named: 'callId'),
          roomId: any(named: 'roomId'),
          targetFps: any(named: 'targetFps'),
          targetBitrateKbps: any(named: 'targetBitrateKbps'),
        ),
      ).thenAnswer((_) async => const ScreenShareStartResult(sourceId: '', awaitingPortal: true));
      final linuxContainer = createContainer(isWayland: true);
      final linuxSub = linuxContainer.listen(screenShareControllerProvider, (_, __) {});
      addTearDown(linuxSub.close);

      final waylandStatus =
          await linuxContainer.read(screenShareControllerProvider.notifier).beginScreenShareFlow();
      expect(waylandStatus, ScreenShareUiStatus.awaitingOsPicker);

      shareEvents
          .add(const ScreenShareNativeEvent(kind: ScreenShareNativeEventKind.portalCanceled));
      await Future<void>.delayed(Duration.zero);
      expect(linuxContainer.read(screenShareControllerProvider).status, ScreenShareUiStatus.idle);

      shareEvents.add(
        const ScreenShareNativeEvent(
          kind: ScreenShareNativeEventKind.portalMissing,
          missingPackages: <String>['pipewire', 'xdg-desktop-portal'],
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(
        linuxContainer.read(screenShareControllerProvider).status,
        ScreenShareUiStatus.portalMissingLinux,
      );
    });
  });
}
