import 'dart:async';

import 'package:chat_client/app/app_lifecycle_observer.dart';
import 'package:chat_client/app/phase4_gateways.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/e2ee/e2ee_gateway.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/entities/transport/telemetry_transport_gateway.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/call_e2e_harness.dart';
import '../../support/group_call_test_harness.dart';

class _MockChatPhase4Sdk extends Mock implements ChatPhase4Sdk {}

class _MockE2eeGateway extends Mock implements E2eeGateway {}

class _MockTelemetryGateway extends Mock implements TelemetryTransportGateway {}

void main() {
  setUpAll(() {
    registerFallbackValue(AppLifecyclePhase.foreground);
  });

  group('SFrame key derivation & epoch rotation on SFU calls (MED-G3-P4-01)', () {
    test('FrbE2eeGateway.deriveSframeKey forwards to SDK and redacts keyB64 in toString', () async {
      final sdk = _MockChatPhase4Sdk();
      when(
        () => sdk.e2eeDeriveSframeKey(roomId: 'r-sf', conversationId: 'c-sf', epoch: 1),
      ).thenAnswer(
        (_) async => const SframeKeyMaterialDto(
          roomId: 'r-sf',
          epoch: 1,
          keyId: 7,
          keyB64: 'super-secret-key-b64',
        ),
      );

      final gateway = FrbE2eeGateway(sdk);
      final material = await gateway.deriveSframeKey(
        roomId: 'r-sf',
        conversationId: 'c-sf',
        keyEpoch: 1,
      );

      expect(material, isNotNull);
      expect(material!.epoch, 1);
      expect(material.keyId, 7);
      expect(material.keyB64, 'super-secret-key-b64');
      expect(material.toString(), isNot(contains('super-secret-key-b64')));
      expect(material.toString(), contains('[REDACTED]'));
    });

    test('GroupCallController derives epoch 1 on sframeRequired join and rotates on leave/kick',
        () async {
      final harness = GroupCallTestHarness();
      addTearDown(harness.dispose);
      final e2eeGateway = _MockE2eeGateway();
      when(
        () => harness.gateway.joinGroupCall(conversationId: 'conv-e2ee', videoEnabled: true),
      ).thenAnswer(
        (_) async => const SfuJoinInfo(
          callId: 'call-sf',
          roomId: 'room-sf',
          sfuSignalingEndpoint: 'wss://sfu.local',
          callJoinToken: 'jwt-sf',
          participantUserIds: <String>['u-local', 'u-bob', 'u-carol'],
          sframeRequired: true,
        ),
      );
      when(
        () => e2eeGateway.deriveSframeKey(
          roomId: any(named: 'roomId'),
          conversationId: any(named: 'conversationId'),
          keyEpoch: any(named: 'keyEpoch'),
        ),
      ).thenAnswer(
        (inv) async => SframeKeyMaterial(
          roomId: inv.namedArguments[#roomId] as String,
          epoch: inv.namedArguments[#keyEpoch] as int,
          keyId: inv.namedArguments[#keyEpoch] as int,
          keyB64: 'k-b64',
        ),
      );

      const session = AuthSessionDto(
        user: UserProfileDto(id: 'u-local', username: 'local', displayName: 'Local'),
        deviceId: 'dev-1',
      );
      final container = ProviderContainer(
        overrides: <Override>[
          sfuCallGatewayProvider.overrideWithValue(harness.gateway),
          webRtcMediaBridgeProvider.overrideWithValue(harness.webRtc),
          callKitBridgeProvider.overrideWithValue(harness.callKit),
          androidCallBridgeProvider.overrideWithValue(harness.androidCall),
          chatCoreSdkProvider.overrideWithValue(harness.coreSdk),
          initialAuthSessionProvider.overrideWithValue(session),
          e2eeGatewayProvider.overrideWithValue(e2eeGateway),
        ],
      );
      addTearDown(container.dispose);
      final sub = container.listen(groupCallControllerProvider, (_, __) {});
      addTearDown(sub.close);

      final notifier = container.read(groupCallControllerProvider.notifier);
      final ok = await notifier.joinOrStartGroupCall(
        conversationId: 'conv-e2ee',
        roomTitle: 'Encrypted Room',
      );
      expect(ok, isTrue);

      final afterJoin = container.read(groupCallControllerProvider);
      expect(afterJoin.sframeActive, isTrue);
      expect(afterJoin.sframeKeyEpoch, 1);
      verify(
        () => e2eeGateway.deriveSframeKey(
          roomId: 'room-sf',
          conversationId: 'conv-e2ee',
          keyEpoch: 1,
        ),
      ).called(1);

      // Peer leaves -> rotates to epoch 2
      await notifier.handleSfuEvent(
        const SfuEventEnvelope(
          roomId: 'room-sf',
          eventType: 'PEER_LEFT',
          peerUserId: 'u-bob',
        ),
      );
      expect(container.read(groupCallControllerProvider).sframeKeyEpoch, 2);
      verify(
        () => e2eeGateway.deriveSframeKey(
          roomId: 'room-sf',
          conversationId: 'conv-e2ee',
          keyEpoch: 2,
        ),
      ).called(1);

      // Remote peer kicked -> rotates to epoch 3
      await notifier.handleSfuEvent(
        const SfuEventEnvelope(
          roomId: 'room-sf',
          eventType: 'PEER_KICKED',
          peerUserId: 'u-carol',
        ),
      );
      expect(container.read(groupCallControllerProvider).sframeKeyEpoch, 3);
      verify(
        () => e2eeGateway.deriveSframeKey(
          roomId: 'room-sf',
          conversationId: 'conv-e2ee',
          keyEpoch: 3,
        ),
      ).called(1);
    });

    test('GroupCallController activates SFrame on inbound CALL_UPGRADE_TO_SFU and skips when false',
        () async {
      final harness = GroupCallTestHarness();
      addTearDown(harness.dispose);
      final e2eeGateway = _MockE2eeGateway();
      when(
        () => harness.gateway.joinGroupCall(conversationId: 'conv-plain', videoEnabled: true),
      ).thenAnswer(
        (_) async => const SfuJoinInfo(
          callId: 'call-plain',
          roomId: 'room-plain',
          sfuSignalingEndpoint: 'wss://sfu.local',
          callJoinToken: 'jwt-plain',
          participantUserIds: <String>['u-local', 'u-bob'],
        ),
      );
      when(
        () => e2eeGateway.deriveSframeKey(
          roomId: any(named: 'roomId'),
          conversationId: any(named: 'conversationId'),
          keyEpoch: any(named: 'keyEpoch'),
        ),
      ).thenAnswer(
        (_) async => const SframeKeyMaterial(
          roomId: 'room-up',
          epoch: 1,
          keyId: 1,
          keyB64: 'k-up',
        ),
      );

      final container = ProviderContainer(
        overrides: <Override>[
          sfuCallGatewayProvider.overrideWithValue(harness.gateway),
          webRtcMediaBridgeProvider.overrideWithValue(harness.webRtc),
          callKitBridgeProvider.overrideWithValue(harness.callKit),
          androidCallBridgeProvider.overrideWithValue(harness.androidCall),
          chatCoreSdkProvider.overrideWithValue(harness.coreSdk),
          e2eeGatewayProvider.overrideWithValue(e2eeGateway),
        ],
      );
      addTearDown(container.dispose);

      final notifier = container.read(groupCallControllerProvider.notifier);
      await notifier.joinOrStartGroupCall(conversationId: 'conv-plain', roomTitle: 'Plain Room');
      expect(container.read(groupCallControllerProvider).sframeActive, isFalse);
      expect(container.read(groupCallControllerProvider).sframeKeyEpoch, 0);
      verifyNever(
        () => e2eeGateway.deriveSframeKey(
          roomId: any(named: 'roomId'),
          conversationId: any(named: 'conversationId'),
          keyEpoch: any(named: 'keyEpoch'),
        ),
      );

      // Inbound CALL_UPGRADE_TO_SFU with sframe_required: true activates SFrame epoch 1
      await notifier.handleSfuEvent(
        const SfuEventEnvelope(
          roomId: 'room-up',
          eventType: 'CALL_UPGRADE_TO_SFU',
          payload: <String, Object?>{
            'call_id': 'call-up',
            'sfu_signaling_endpoint': 'wss://sfu.local',
            'call_join_token': 'jwt-up',
            'participant_user_ids': <String>['u-local', 'u-bob', 'u-carol'],
            'sframe_required': true,
          },
        ),
      );
      final upgraded = container.read(groupCallControllerProvider);
      expect(upgraded.sframeActive, isTrue);
      expect(upgraded.sframeKeyEpoch, 1);
      verify(
        () => e2eeGateway.deriveSframeKey(
          roomId: 'room-up',
          conversationId: 'conv-plain',
          keyEpoch: 1,
        ),
      ).called(1);
    });
  });

  group('Opt-in Telemetry auto-flush & lifecycle hook (MED-G3-P4-02)', () {
    test('FrbTelemetryTransportGateway never flushes when opt-in is false and flushes when true',
        () async {
      final sdk = _MockChatPhase4Sdk();
      var optIn = false;
      when(sdk.getTelemetryStatus).thenAnswer(
        (_) async => TelemetryStatusDto(
          optInEnabled: optIn,
          sampleRateBps: 1000,
          queuedEvents: 3,
        ),
      );
      when(sdk.flushTelemetryNow).thenAnswer((_) async => 3);

      final gateway = FrbTelemetryTransportGateway(sdk);

      // Opt-in = false -> returns 0 and NEVER calls flushTelemetryNow
      final skipped = await gateway.flushTelemetryIfOptedIn();
      expect(skipped, 0);
      verifyNever(sdk.flushTelemetryNow);

      // Opt-in = true -> flushes queued events
      optIn = true;
      final flushed = await gateway.flushTelemetryIfOptedIn();
      expect(flushed, 3);
      verify(sdk.flushTelemetryNow).called(1);
    });

    testWidgets('AppLifecycleObserver invokes flushTelemetryIfOptedIn on foreground & background',
        (tester) async {
      final coreSdk = MockChatCoreSdk();
      final telemetryGateway = _MockTelemetryGateway();
      final connectivity = StreamController<List<ConnectivityResult>>.broadcast();
      addTearDown(connectivity.close);

      when(() => coreSdk.onAppLifecycleChanged(any())).thenAnswer((_) async {});
      when(telemetryGateway.flushTelemetryIfOptedIn).thenAnswer((_) async => 2);

      const session = AuthSessionDto(
        user: UserProfileDto(id: 'u-1', username: 'alice', displayName: 'Alice'),
        deviceId: 'dev-1',
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: <Override>[
            chatCoreSdkProvider.overrideWithValue(coreSdk),
            connectivityStreamProvider.overrideWith((_) => connectivity.stream),
            initialAuthSessionProvider.overrideWithValue(session),
            telemetryTransportGatewayProvider.overrideWithValue(telemetryGateway),
          ],
          child: const MaterialApp(home: AppLifecycleObserver(child: SizedBox.shrink())),
        ),
      );
      await tester.pump();

      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await tester.pump();
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
      await tester.pump();

      verify(telemetryGateway.flushTelemetryIfOptedIn).called(2);
    });
  });
}
