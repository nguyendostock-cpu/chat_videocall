import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/pages/call/call_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../support/call_e2e_harness.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(registerCallFallbackValues);

  group('Phase 2 E2E: 1-1 P2P Call (Invite -> Answer -> Audio-First -> ICE Restart -> Hangup)', () {
    testWidgets(
      'should execute full 1-1 video call lifecycle with Texture rendering and banners',
      (tester) async {
        // Arrange
        final harness = CallTestHarness();
        addTearDown(harness.dispose);

        when(harness.callSdk.getIceServers).thenAnswer(
          (_) async => const IceServersConfigDto(
            ttlSecs: 43200,
            iceServers: <IceServerDto>[
              IceServerDto(urls: <String>['stun:turn.example:3478']),
              IceServerDto(
                urls: <String>['turns:turn.example:443?transport=tcp'],
                username: '1700000:u-alice',
                credential: 'ephemeral-hmac',
              ),
            ],
          ),
        );
        when(
          () => harness.webRtc.createOffer(
            callId: any(named: 'callId'),
            videoEnabled: true,
            iceServers: any(named: 'iceServers'),
          ),
        ).thenAnswer(
          (_) async => const WebRtcSessionResult(
            sdp: 'v=0-offer-e2e',
            localTextureId: 101,
            remoteTextureId: 202,
          ),
        );
        when(
          () => harness.callSdk.callStart1to1(
            conversationId: 'conv-e2e-call',
            mediaKind: CallMediaKindDto.video,
            sdpOffer: 'v=0-offer-e2e',
          ),
        ).thenAnswer((_) async => 'call-e2e-1');
        when(
          () => harness.webRtc.setRemoteDescription(
            callId: 'call-e2e-1',
            sdp: any(named: 'sdp'),
            isOffer: any(named: 'isOffer'),
          ),
        ).thenAnswer((_) async {});
        when(() => harness.webRtc.createIceRestartOffer(callId: 'call-e2e-1'))
            .thenAnswer((_) async => 'v=0-restart-e2e');
        when(
          () => harness.callSdk.callSendIceRestart(
            callId: 'call-e2e-1',
            sdp: 'v=0-restart-e2e',
            isAnswer: false,
          ),
        ).thenAnswer((_) async {});
        when(() => harness.callSdk.callHangup(callId: 'call-e2e-1', reason: 'NORMAL'))
            .thenAnswer((_) async {});

        final container = harness.createContainer();
        addTearDown(container.dispose);

        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: const MaterialApp(home: CallPage(callId: 'call-e2e-1')),
          ),
        );

        // Act 1: Invite
        final startedId = await container.read(callControllerProvider.notifier).startOutgoingCall(
              conversationId: 'conv-e2e-call',
              peerUserId: 'u-bob',
              peerDisplayName: 'Bob Nguyễn',
              mediaKind: CallMediaKind.video,
            );
        await tester.pumpAndSettle();

        // Assert 1
        expect(startedId, 'call-e2e-1');
        expect(find.byType(Texture), findsNWidgets(2));
        verify(
          () => harness.webRtc.rebindSession(
            fromCallId: any(named: 'fromCallId'),
            toCallId: 'call-e2e-1',
          ),
        ).called(1);
        verify(
          () => harness.androidCall.registerTelecomConnection(
            callId: 'call-e2e-1',
            callerName: 'Bob Nguyễn',
            isOutgoing: true,
          ),
        ).called(1);

        // Act 2: Remote Answer directly activates call & cancels CallKit watchdog
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-e2e-1',
            eventType: 'ANSWER',
            payloadJson: '{"sdp_answer":"v=0-answer-e2e"}',
          ),
        );
        await tester.pumpAndSettle();

        // Assert 2
        expect(container.read(callControllerProvider).phase, CallUiPhase.active);
        expect(container.read(callControllerProvider).connectedAtMs, isNotNull);
        verify(() => harness.callKit.reportCallConnected(callId: 'call-e2e-1')).called(1);

        // Act 3: Audio-First Fallback -> shows banner and pauses Texture rendering
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-e2e-1',
            eventType: 'AUDIO_FIRST_FALLBACK',
            payloadJson: '{"audio_first_fallback_active":true}',
          ),
        );
        await tester.pumpAndSettle();

        // Assert 3
        expect(find.text(L10nKeys.resolve(L10nKeys.callAudioFirstBanner)), findsOneWidget);
        expect(find.byType(Texture), findsNothing);

        // Act 4: ICE Restart on Wi-Fi <-> Cellular handover
        await container.read(callControllerProvider.notifier).triggerIceRestart();
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));

        // Assert 4
        expect(find.text(L10nKeys.resolve(L10nKeys.callReconnectingBanner)), findsWidgets);
        verify(
          () => harness.callSdk.callSendIceRestart(
            callId: 'call-e2e-1',
            sdp: 'v=0-restart-e2e',
            isAnswer: false,
          ),
        ).called(1);

        // Act 5: Hangup via UI button -> ends call and disposes WebRTC + CallKit + Telecom + FGS
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionHangup)));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));

        // Assert 5
        expect(container.read(callControllerProvider).phase, CallUiPhase.ended);
        verify(() => harness.callSdk.callHangup(callId: 'call-e2e-1', reason: 'NORMAL')).called(1);
        verify(() => harness.webRtc.disposeSession(callId: 'call-e2e-1')).called(1);
        verify(() => harness.androidCall.dismissIncomingCallNotification(callId: 'call-e2e-1'))
            .called(1);
        verify(
          () => harness.androidCall.endTelecomConnection(callId: 'call-e2e-1', reason: 'NORMAL'),
        ).called(1);
        verify(() => harness.androidCall.stopCallForegroundService(callId: 'call-e2e-1')).called(1);
      },
    );
  });
}
