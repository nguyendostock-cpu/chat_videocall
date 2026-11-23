import 'dart:convert';

import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/call/screen_share_controller.dart';
import 'package:chat_client/features/call/sfu_media_transport_session.dart';
import 'package:chat_client/shared/platform/screen_share_bridge.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/group_call_test_harness.dart';

const _kRecvTransportUuid = '01950000-0000-7000-8000-000000000001';
const _kSendTransportUuid = '01950000-0000-7000-8000-000000000002';
const _kCamProducerUuid = '01950000-0000-7000-8000-000000000010';
const _kCamConsumerUuid = '01950000-0000-7000-8000-000000000011';
const _kScreenProducerUuid = '01950000-0000-7000-8000-000000000020';
const _kScreenConsumerUuid = '01950000-0000-7000-8000-000000000021';
const _kLocalScreenProducerUuid = '01950000-0000-7000-8000-000000000030';

void main() {
  late GroupCallTestHarness harness;

  setUp(() => harness = GroupCallTestHarness());
  tearDown(() => harness.dispose());

  group('BLK-G3-P3-02 & MED-G3-P3-01: Real UUID CONSUME & SFU Screen Share', () {
    test('consumes JOIN active_producers & NEW_PRODUCER with real UUIDs and skips non-UUID control',
        () async {
      when(() => harness.gateway.joinGroupCall(conversationId: 'conv-sfu', videoEnabled: true))
          .thenAnswer(
        (_) async => const SfuJoinInfo(
          callId: 'call-sfu',
          roomId: 'room-sfu',
          sfuSignalingEndpoint: 'wss://sfu.local',
          callJoinToken: 'jwt-sfu',
          participantUserIds: <String>['u-local', 'u-peer-a', 'u-peer-b'],
        ),
      );
      when(
        () => harness.gateway.sfuSendControl(
          roomId: 'room-sfu',
          action: any(named: 'action'),
          params: any(named: 'params'),
        ),
      ).thenAnswer((inv) async {
        final action = inv.namedArguments[#action] as String;
        final params = inv.namedArguments[#params] as Map<String, Object?>;
        if (action == 'JOIN') {
          return jsonEncode(<String, Object?>{
            'active_producers': <Map<String, Object?>>[
              <String, Object?>{
                'producer_id': _kCamProducerUuid,
                'user_id': 'u-peer-a',
                'kind': 'video',
                'source_kind': 'camera',
              },
            ],
          });
        }
        if (action == 'CREATE_TRANSPORT' && params['direction'] == 'recv') {
          return jsonEncode(<String, Object?>{'transport_id': _kRecvTransportUuid});
        }
        if (action == 'CONSUME' && params['producer_id'] == _kCamProducerUuid) {
          return jsonEncode(<String, Object?>{'consumer_id': _kCamConsumerUuid});
        }
        if (action == 'CONSUME' && params['producer_id'] == _kScreenProducerUuid) {
          return jsonEncode(<String, Object?>{'consumer_id': _kScreenConsumerUuid});
        }
        return '{}';
      });

      final container = harness.createContainer();
      addTearDown(container.dispose);
      final sub = container.listen(groupCallControllerProvider, (_, __) {});
      addTearDown(sub.close);

      // Act 1: Join room and verify real UUID consumer for u-peer-a, null for u-peer-b
      await container.read(groupCallControllerProvider.notifier).joinOrStartGroupCall(
            conversationId: 'conv-sfu',
            roomTitle: 'SFU Real UUID',
          );
      final peerA = container
          .read(groupCallControllerProvider)
          .participants
          .firstWhere((p) => p.userId == 'u-peer-a');
      final peerB = container
          .read(groupCallControllerProvider)
          .participants
          .firstWhere((p) => p.userId == 'u-peer-b');
      expect(peerA.videoConsumerId, _kCamConsumerUuid);
      expect(isValidSfuUuid(peerA.videoConsumerId), isTrue);
      expect(peerB.videoConsumerId, isNull);
      expect(peerB.producerId, isNull);

      // Act 2: Pin & pause u-peer-b (no consumerId) -> NEVER sends fake UUID to SFU
      await container.read(groupCallControllerProvider.notifier).togglePinParticipant('u-peer-b');
      await container
          .read(groupCallControllerProvider.notifier)
          .toggleParticipantVideoPaused('u-peer-b');
      verifyNever(
        () => harness.gateway.sfuSendControl(
          roomId: 'room-sfu',
          action: 'SET_LAYERS',
          params: any(named: 'params'),
        ),
      );
      verifyNever(
        () => harness.gateway.sfuSendControl(
          roomId: 'room-sfu',
          action: 'PAUSE_CONSUMER',
          params: any(named: 'params'),
        ),
      );

      // Act 3: Pin & pause u-peer-a (real UUID) -> sends exact real UUID
      await container.read(groupCallControllerProvider.notifier).togglePinParticipant('u-peer-a');
      await container
          .read(groupCallControllerProvider.notifier)
          .toggleParticipantVideoPaused('u-peer-a');
      verify(
        () => harness.gateway.sfuSendControl(
          roomId: 'room-sfu',
          action: 'SET_LAYERS',
          params: <String, Object?>{'consumer_id': _kCamConsumerUuid, 'spatial': 2, 'temporal': 2},
        ),
      ).called(1);
      verify(
        () => harness.gateway.sfuSendControl(
          roomId: 'room-sfu',
          action: 'PAUSE_CONSUMER',
          params: <String, Object?>{'consumer_id': _kCamConsumerUuid},
        ),
      ).called(1);

      // Act 4: Remote NEW_PRODUCER with kind="video", source_kind="screen_share" -> opens stage
      harness.sfuEvents.add(
        const SfuEventEnvelope(
          roomId: 'room-sfu',
          eventType: 'NEW_PRODUCER',
          peerUserId: 'u-peer-a',
          payload: <String, Object?>{
            'producer_id': _kScreenProducerUuid,
            'kind': 'video',
            'source_kind': 'screen_share',
          },
        ),
      );
      await Future<void>.delayed(Duration.zero);
      final activeShare = container.read(groupCallControllerProvider).activeScreenShare;
      expect(activeShare?.producerId, _kScreenProducerUuid);
      expect(activeShare?.consumerId, _kScreenConsumerUuid);
      verify(
        () => harness.gateway.sfuSendControl(
          roomId: 'room-sfu',
          action: 'CREATE_TRANSPORT',
          params: const <String, Object?>{'direction': 'recv'},
        ),
      ).called(1);

      // Act 5: PRODUCER_CLOSED with kind="video", source_kind="screen_share" closes stage only
      harness.sfuEvents.add(
        const SfuEventEnvelope(
          roomId: 'room-sfu',
          eventType: 'PRODUCER_CLOSED',
          peerUserId: 'u-peer-a',
          payload: <String, Object?>{
            'producer_id': _kScreenProducerUuid,
            'kind': 'video',
            'source_kind': 'screen_share',
          },
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(groupCallControllerProvider).activeScreenShare, isNull);
      expect(
        container
            .read(groupCallControllerProvider)
            .participants
            .firstWhere((p) => p.userId == 'u-peer-a')
            .cameraEnabled,
        isTrue,
      );
    });

    test('publishes local ScreenShare via CREATE_TRANSPORT(send) + PRODUCE(screen_share)',
        () async {
      when(() => harness.gateway.joinGroupCall(conversationId: 'conv-ss', videoEnabled: true))
          .thenAnswer(
        (_) async => const SfuJoinInfo(
          callId: 'call-ss',
          roomId: 'room-ss',
          sfuSignalingEndpoint: 'wss://sfu.local',
          callJoinToken: 'jwt-ss',
          participantUserIds: <String>['u-local', 'u-peer'],
        ),
      );
      when(
        () => harness.gateway.sfuSendControl(
          roomId: 'room-ss',
          action: any(named: 'action'),
          params: any(named: 'params'),
        ),
      ).thenAnswer((inv) async {
        final action = inv.namedArguments[#action] as String;
        if (action == 'CREATE_TRANSPORT') {
          return jsonEncode(<String, Object?>{'transport_id': _kSendTransportUuid});
        }
        if (action == 'PRODUCE') {
          return jsonEncode(<String, Object?>{'producer_id': _kLocalScreenProducerUuid});
        }
        return '{}';
      });
      when(
        () => harness.screenShareBridge.startScreenShare(
          sourceId: any(named: 'sourceId'),
          callId: any(named: 'callId'),
          roomId: any(named: 'roomId'),
          targetFps: any(named: 'targetFps'),
          targetBitrateKbps: any(named: 'targetBitrateKbps'),
        ),
      ).thenAnswer(
        (_) async => const ScreenShareStartResult(sourceId: 'win-1', title: 'IDE', textureId: 77),
      );
      when(
        () => harness.screenShareBridge.stopScreenShare(
          sourceId: any(named: 'sourceId'),
          textureId: any(named: 'textureId'),
        ),
      ).thenAnswer((_) async => true);

      final container = harness.createContainer();
      addTearDown(container.dispose);
      final subG = container.listen(groupCallControllerProvider, (_, __) {});
      final subS = container.listen(screenShareControllerProvider, (_, __) {});
      addTearDown(subG.close);
      addTearDown(subS.close);

      await container.read(groupCallControllerProvider.notifier).joinOrStartGroupCall(
            conversationId: 'conv-ss',
            roomTitle: 'Share Room',
          );

      // Act 1: Start local capture -> sends CREATE_TRANSPORT(send) + PRODUCE(screen_share)
      final started = await container
          .read(screenShareControllerProvider.notifier)
          .startCapture(sourceId: 'win-1', sourceTitle: 'IDE');
      expect(started, isTrue);
      expect(
        container.read(groupCallControllerProvider).activeScreenShare?.producerId,
        _kLocalScreenProducerUuid,
      );
      verify(
        () => harness.gateway.sfuSendControl(
          roomId: 'room-ss',
          action: 'PRODUCE',
          params: const <String, Object?>{
            'transport_id': _kSendTransportUuid,
            'kind': 'video',
            'source_kind': 'screen_share',
          },
        ),
      ).called(1);

      // Act 2: Stop sharing -> clears local producer & keeps group call active
      await container.read(screenShareControllerProvider.notifier).stopSharing();
      expect(container.read(groupCallControllerProvider).activeScreenShare, isNull);
      expect(container.read(groupCallControllerProvider).phase, GroupCallPhase.active);
    });
  });
}
