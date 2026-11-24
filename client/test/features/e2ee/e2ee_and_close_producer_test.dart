import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/e2ee/e2ee_gateway.dart';
import 'package:chat_client/features/call/frb_sfu_call_gateway.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/call/screen_share_controller.dart';
import 'package:chat_client/features/e2ee/e2ee_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/screen_share_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/group_call_test_harness.dart';

class _MockE2eeGateway extends Mock implements E2eeGateway {}

class _MockChatCallSdk extends Mock implements ChatCallSdk {}

const String _k60Digits = '148295031792841660247310528940415628071395428163093728164950';
const String _kWrongDigits = '000005031792841660247310528940415628071395428163093728164950';

SafetyNumberView _sampleSafety({E2eeTrustStatus trust = E2eeTrustStatus.unverified}) {
  return SafetyNumberView(
    conversationId: 'conv-e2ee',
    peerUserId: 'u-minh',
    peerDisplayName: 'Minh Kỹ sư',
    peerUsername: 'minh',
    groups: SafetyNumberView.parse12Groups(_k60Digits),
    qrMatrix: QrMatrixView.deterministic(_k60Digits),
    trustStatus: trust,
  );
}

void main() {
  group('E2eeController (Safety Number 60 digits, Key Change, Desync & Error)', () {
    late _MockE2eeGateway gateway;

    setUp(() {
      gateway = _MockE2eeGateway();
    });

    test('should toggle E2EE, verify 60-digit match, and reject mismatch', () async {
      // Arrange
      when(() => gateway.getConversationSecurity('conv-e2ee')).thenAnswer(
        (_) async => ConversationE2eeState(
          conversationId: 'conv-e2ee',
          enabled: true,
          sframeEnabled: true,
          safetyNumbers: <SafetyNumberView>[_sampleSafety()],
        ),
      );
      when(
        () => gateway.markSafetyNumberVerified(conversationId: 'conv-e2ee', peerUserId: 'u-minh'),
      ).thenAnswer((_) async => _sampleSafety(trust: E2eeTrustStatus.verified));

      final container = ProviderContainer(
        overrides: [e2eeGatewayProvider.overrideWithValue(gateway)],
      );
      addTearDown(container.dispose);
      final sub = container.listen(e2eeControllerProvider('conv-e2ee'), (_, __) {});
      addTearDown(sub.close);
      await Future<void>.delayed(Duration.zero);

      // Act 1: Mismatch 60 digits
      final notifier = container.read(e2eeControllerProvider('conv-e2ee').notifier);
      final badMatch = await notifier.verifySafetyNumberDigits(
        peerUserId: 'u-minh',
        rawInput: _kWrongDigits,
      );

      // Assert 1
      expect(badMatch, isFalse);
      expect(
        container.read(e2eeControllerProvider('conv-e2ee')).matchStatus,
        SafetyNumberMatchStatus.mismatched,
      );

      // Act 2: Exact 60 digits with spaces
      final goodMatch = await notifier.verifySafetyNumberDigits(
        peerUserId: 'u-minh',
        rawInput: SafetyNumberView.parse12Groups(_k60Digits).join(' '),
      );

      // Assert 2
      expect(goodMatch, isTrue);
      final state = container.read(e2eeControllerProvider('conv-e2ee'));
      expect(state.matchStatus, SafetyNumberMatchStatus.matched);
      expect(state.allPeersVerified, isTrue);
    });

    test('should handle Key Change acceptance, Desync 3s cooldown, and error state', () async {
      // Arrange
      when(() => gateway.getConversationSecurity('conv-e2ee')).thenAnswer(
        (_) async => const ConversationE2eeState(
          conversationId: 'conv-e2ee',
          enabled: true,
          activeKeyChanges: <E2eeKeyChangeNotice>[
            E2eeKeyChangeNotice(
              conversationId: 'conv-e2ee',
              peerUserId: 'u-minh',
              peerDisplayName: 'Minh',
              peerUsername: 'minh',
              detectedAtMs: 1700000000,
            ),
          ],
          desyncMessageIds: <String>{'msg-desync-1'},
        ),
      );
      when(() => gateway.acceptPeerKeyChange(conversationId: 'conv-e2ee', peerUserId: 'u-minh'))
          .thenAnswer((_) async {});
      when(
        () => gateway.requestE2eeResync(conversationId: 'conv-e2ee', messageId: 'msg-desync-1'),
      ).thenAnswer((_) async => true);

      final container = ProviderContainer(
        overrides: [e2eeGatewayProvider.overrideWithValue(gateway)],
      );
      addTearDown(container.dispose);
      final sub = container.listen(e2eeControllerProvider('conv-e2ee'), (_, __) {});
      addTearDown(sub.close);
      await Future<void>.delayed(Duration.zero);

      final notifier = container.read(e2eeControllerProvider('conv-e2ee').notifier);

      // Act 1: Accept key change
      final accepted = await notifier.acceptKeyChange('u-minh');
      expect(accepted, isTrue);
      expect(container.read(e2eeControllerProvider('conv-e2ee')).hasUnverifiedKeyChange, isFalse);

      // Act 2: Resync enforces 3s cooldown on immediate duplicate tap
      final firstResync = await notifier.requestResync('msg-desync-1', nowMs: 10000);
      final throttled = await notifier.requestResync('msg-desync-1', nowMs: 11000);
      expect(firstResync, isTrue);
      expect(throttled, isFalse);
      expect(container.read(e2eeControllerProvider('conv-e2ee')).desyncMessageIds, isEmpty);

      // Act 3: Error propagation
      when(() => gateway.setConversationE2eeEnabled(conversationId: 'conv-e2ee', enabled: false))
          .thenThrow(
        const CoreError(
          code: CoreErrorCode.forbidden,
          isRetryable: false,
          userHintKey: L10nKeys.errorForbidden,
        ),
      );
      final toggled = await notifier.setE2eeEnabled(false);
      expect(toggled, isFalse);
      expect(
        container.read(e2eeControllerProvider('conv-e2ee')).errorMessage,
        L10nKeys.resolve(L10nKeys.errorForbidden),
      );
    });
  });

  group('CLOSE_PRODUCER (`LOW-G3-P3-01`) in FrbSfuCallGateway & GroupCallController', () {
    test('FrbSfuCallGateway.closeProducer forwards CLOSE_PRODUCER control action', () async {
      // Arrange
      final callSdk = _MockChatCallSdk();
      when(
        () => callSdk.sfuSendControl(
          roomId: 'room-1',
          action: 'CLOSE_PRODUCER',
          jsonParams: '{"producer_id":"prod-cam-1"}',
        ),
      ).thenAnswer((_) async => '{"closed":true}');
      final frbGateway = FrbSfuCallGateway(callSdk);

      // Act
      await frbGateway.closeProducer(roomId: 'room-1', producerId: 'prod-cam-1');

      // Assert
      verify(
        () => callSdk.sfuSendControl(
          roomId: 'room-1',
          action: 'CLOSE_PRODUCER',
          jsonParams: '{"producer_id":"prod-cam-1"}',
        ),
      ).called(1);
    });

    test('GroupCallController sends closeProducer when stopping screen share & disabling camera',
        () async {
      // Arrange
      final harness = GroupCallTestHarness();
      addTearDown(harness.dispose);
      when(() => harness.gateway.joinGroupCall(conversationId: 'conv-cp', videoEnabled: true))
          .thenAnswer(
        (_) async => const SfuJoinInfo(
          callId: 'call-cp',
          roomId: 'room-cp',
          sfuSignalingEndpoint: 'wss://sfu.local',
          callJoinToken: 'jwt',
          participantUserIds: <String>['u-local', 'u-peer'],
        ),
      );
      when(
        () => harness.gateway.sfuSendControl(
          roomId: 'room-cp',
          action: 'CREATE_TRANSPORT',
          params: any(named: 'params'),
        ),
      ).thenAnswer(
        (_) async => '{"transport_id":"01950000-0000-7000-8000-000000000002"}',
      );
      when(
        () => harness.gateway.sfuSendControl(
          roomId: 'room-cp',
          action: 'PRODUCE',
          params: any(named: 'params'),
        ),
      ).thenAnswer(
        (_) async => '{"producer_id":"01950000-0000-7000-8000-000000000099"}',
      );
      when(
        () => harness.gateway.closeProducer(
          roomId: any(named: 'roomId'),
          producerId: any(named: 'producerId'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => harness.screenShareBridge.startScreenShare(
          sourceId: any(named: 'sourceId'),
          callId: any(named: 'callId'),
          roomId: any(named: 'roomId'),
          targetFps: any(named: 'targetFps'),
          targetBitrateKbps: any(named: 'targetBitrateKbps'),
        ),
      ).thenAnswer(
        (_) async => const ScreenShareStartResult(sourceId: 'win-1', title: 'Code', textureId: 5),
      );
      when(
        () => harness.screenShareBridge.stopScreenShare(
          sourceId: any(named: 'sourceId'),
          textureId: any(named: 'textureId'),
        ),
      ).thenAnswer((_) async => true);
      when(() => harness.webRtc.setCameraEnabled(callId: any(named: 'callId'), enabled: false))
          .thenAnswer((_) async {});

      final container = harness.createContainer();
      addTearDown(container.dispose);
      final subG = container.listen(groupCallControllerProvider, (_, __) {});
      final subS = container.listen(screenShareControllerProvider, (_, __) {});
      addTearDown(subG.close);
      addTearDown(subS.close);

      await container.read(groupCallControllerProvider.notifier).joinOrStartGroupCall(
        conversationId: 'conv-cp',
        roomTitle: 'Close Producer Room',
        seedParticipants: const <SfuParticipantView>[
          SfuParticipantView(
            userId: 'u-local',
            displayName: 'Bạn',
            producerId: 'prod-local-cam',
            isLocal: true,
            cameraEnabled: true,
          ),
          SfuParticipantView(userId: 'u-peer', displayName: 'Peer'),
        ],
      );

      // Act 1: Start & stop screen share -> closeProducer called for screen producer
      await container
          .read(screenShareControllerProvider.notifier)
          .startCapture(sourceId: 'win-1', sourceTitle: 'Code');
      await container.read(screenShareControllerProvider.notifier).stopSharing();

      verify(
        () => harness.gateway.closeProducer(
          roomId: 'room-cp',
          producerId: '01950000-0000-7000-8000-000000000099',
        ),
      ).called(1);

      // Act 2: Turn camera off -> closeProducer called for local camera producer
      await container.read(groupCallControllerProvider.notifier).toggleCamera();
      verify(
        () => harness.gateway.closeProducer(roomId: 'room-cp', producerId: 'prod-local-cam'),
      ).called(1);
    });
  });
}
