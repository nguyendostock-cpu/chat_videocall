import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/call_e2e_harness.dart';

void main() {
  late CallTestHarness harness;

  setUpAll(registerCallFallbackValues);

  setUp(() {
    harness = CallTestHarness();
  });

  tearDown(() => harness.dispose());

  group('CallController lifecycle, Audio-First fallback & ICE restart', () {
    test('should start outgoing video call, rebind session, connect, toggle mic, and hangup',
        () async {
      // Arrange
      when(() => harness.callSdk.getIceServers()).thenAnswer(
        (_) async => const IceServersConfigDto(
          ttlSecs: 43200,
          iceServers: <IceServerDto>[
            IceServerDto(urls: <String>['stun:turn.example.com:3478']),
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
          sdp: 'v=0-offer',
          localTextureId: 11,
          remoteTextureId: 22,
        ),
      );
      when(
        () => harness.callSdk.callStart1to1(
          conversationId: 'conv-1',
          mediaKind: CallMediaKindDto.video,
          sdpOffer: 'v=0-offer',
        ),
      ).thenAnswer((_) async => 'call-100');
      when(
        () => harness.webRtc.setRemoteDescription(
          callId: 'call-100',
          sdp: 'v=0-answer',
          isOffer: false,
        ),
      ).thenAnswer((_) async {});
      when(() => harness.webRtc.setMicMuted(callId: 'call-100', muted: true))
          .thenAnswer((_) async {});
      when(
        () => harness.callSdk.callUpdateMediaState(
          callId: 'call-100',
          state: any(named: 'state'),
        ),
      ).thenAnswer((_) async {});
      when(() => harness.callSdk.callHangup(callId: 'call-100', reason: 'NORMAL'))
          .thenAnswer((_) async {});

      final container = harness.createContainer();
      addTearDown(container.dispose);
      final sub = container.listen(callControllerProvider, (_, __) {});
      addTearDown(sub.close);

      // Act 1: Start outgoing call
      final callId = await container.read(callControllerProvider.notifier).startOutgoingCall(
            conversationId: 'conv-1',
            peerUserId: 'u-bob',
            peerDisplayName: 'Bob',
            mediaKind: CallMediaKind.video,
          );

      // Assert OutgoingRinging + rebindSession + Telecom registration
      expect(callId, 'call-100');
      var view = container.read(callControllerProvider);
      expect(view.phase, CallUiPhase.outgoingRinging);
      expect(view.localTextureId, 11);
      expect(view.remoteTextureId, 22);
      verify(
        () => harness.webRtc.rebindSession(
          fromCallId: any(named: 'fromCallId'),
          toCallId: 'call-100',
        ),
      ).called(1);
      verify(
        () => harness.androidCall.registerTelecomConnection(
          callId: 'call-100',
          callerName: 'Bob',
          isOutgoing: true,
        ),
      ).called(1);

      // Act 2: Answer directly activates call & reports CallKit connected
      harness.callEvents.add(
        const CallSignalEventDto(
          callId: 'call-100',
          eventType: 'ANSWER',
          payloadJson: '{"sdp_answer":"v=0-answer"}',
        ),
      );
      await Future<void>.delayed(Duration.zero);
      final afterAnswer = container.read(callControllerProvider);
      expect(afterAnswer.phase, CallUiPhase.active);
      expect(afterAnswer.connectedAtMs, isNotNull);
      verify(() => harness.callKit.reportCallConnected(callId: 'call-100')).called(1);

      // Idempotent CONNECTED event preserves connectedAtMs
      harness.callEvents.add(
        const CallSignalEventDto(
          callId: 'call-100',
          eventType: 'CONNECTED',
          payloadJson: '{}',
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(callControllerProvider).phase, CallUiPhase.active);
      expect(container.read(callControllerProvider).connectedAtMs, afterAnswer.connectedAtMs);

      harness.callEvents.add(
        const CallSignalEventDto(
          callId: 'call-100',
          eventType: 'AUDIO_FIRST_FALLBACK',
          payloadJson: '{"audio_first_fallback_active":true}',
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(callControllerProvider).controls.audioFirstFallbackActive, isTrue);

      // Act 3: Toggle mic (syncs WebRTC + CallKit) and hangup
      await container.read(callControllerProvider.notifier).toggleMic();
      expect(container.read(callControllerProvider).controls.micMuted, isTrue);
      verify(() => harness.callKit.setMuted(callId: 'call-100', muted: true)).called(1);

      await container.read(callControllerProvider.notifier).hangup();

      // Assert 3
      view = container.read(callControllerProvider);
      expect(view.phase, CallUiPhase.ended);
      verify(() => harness.webRtc.disposeSession(callId: 'call-100')).called(1);
      verify(() => harness.androidCall.dismissIncomingCallNotification(callId: 'call-100'))
          .called(1);
      verify(() => harness.androidCall.endTelecomConnection(callId: 'call-100', reason: 'NORMAL'))
          .called(1);
    });

    test('should handle incoming call push, accept with video, and trigger ICE restart', () async {
      // Arrange
      when(
        () => harness.callSdk.handleIncomingCallPush(
          callId: 'call-in-1',
          conversationId: 'conv-2',
          callerUserId: 'u-alice',
          callerDisplayName: 'Alice',
          mediaKind: CallMediaKindDto.video,
          createdAtMs: 1700000000,
          sdpOffer: 'v=0-in-offer',
        ),
      ).thenAnswer((_) async {});
      when(() => harness.callSdk.getIceServers()).thenAnswer(
        (_) async => const IceServersConfigDto(ttlSecs: 43200, iceServers: <IceServerDto>[]),
      );
      when(
        () => harness.webRtc.createAnswer(
          callId: 'call-in-1',
          remoteSdpOffer: 'v=0-in-offer',
          videoEnabled: true,
          iceServers: any(named: 'iceServers'),
        ),
      ).thenAnswer(
        (_) async => const WebRtcSessionResult(
          sdp: 'v=0-in-answer',
          localTextureId: 3,
          remoteTextureId: 4,
        ),
      );
      when(() => harness.callSdk.callAnswer(callId: 'call-in-1', sdpAnswer: 'v=0-in-answer'))
          .thenAnswer((_) async {});
      when(() => harness.webRtc.createIceRestartOffer(callId: 'call-in-1'))
          .thenAnswer((_) async => 'v=0-restart');
      when(
        () => harness.callSdk.callSendIceRestart(
          callId: 'call-in-1',
          sdp: 'v=0-restart',
          isAnswer: false,
        ),
      ).thenAnswer((_) async {});

      final container = harness.createContainer();
      addTearDown(container.dispose);
      final notifier = container.read(callControllerProvider.notifier);

      // Act
      await notifier.receiveIncomingPush(
        callId: 'call-in-1',
        conversationId: 'conv-2',
        callerUserId: 'u-alice',
        callerDisplayName: 'Alice',
        mediaKind: CallMediaKind.video,
        createdAtMs: 1700000000,
        sdpOffer: 'v=0-in-offer',
      );
      expect(container.read(callControllerProvider).phase, CallUiPhase.incomingRinging);
      verify(
        () => harness.androidCall.showIncomingCallNotification(
          callId: 'call-in-1',
          conversationId: 'conv-2',
          callerName: 'Alice',
          hasVideo: true,
          createdAtMs: 1700000000,
        ),
      ).called(1);

      await notifier.acceptIncomingCall(withVideo: true);
      final accepted = container.read(callControllerProvider);
      expect(accepted.phase, CallUiPhase.active);
      expect(accepted.connectedAtMs, isNotNull);
      verify(() => harness.callKit.reportCallConnected(callId: 'call-in-1')).called(1);

      await notifier.triggerIceRestart();

      // Assert
      expect(container.read(callControllerProvider).phase, CallUiPhase.reconnecting);
      verify(
        () => harness.callSdk.callSendIceRestart(
          callId: 'call-in-1',
          sdp: 'v=0-restart',
          isAnswer: false,
        ),
      ).called(1);
    });
  });
}
