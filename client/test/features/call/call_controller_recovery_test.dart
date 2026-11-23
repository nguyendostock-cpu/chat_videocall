import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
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

  group('CallController error recovery & ANSWERED_ELSEWHERE multi-device guard', () {
    test('should preserve CallKit 10s watchdog and not report connected when callAnswer fails',
        () async {
      // Arrange
      when(
        () => harness.callSdk.handleIncomingCallPush(
          callId: 'call-fail-1',
          conversationId: 'conv-fail',
          callerUserId: 'u-alice',
          callerDisplayName: 'Alice',
          mediaKind: CallMediaKindDto.audio,
          createdAtMs: 1700000001,
          sdpOffer: 'v=0-fail-offer',
        ),
      ).thenAnswer((_) async {});
      when(() => harness.callSdk.getIceServers()).thenAnswer(
        (_) async => const IceServersConfigDto(ttlSecs: 43200, iceServers: <IceServerDto>[]),
      );
      when(
        () => harness.webRtc.createAnswer(
          callId: 'call-fail-1',
          remoteSdpOffer: 'v=0-fail-offer',
          videoEnabled: false,
          iceServers: any(named: 'iceServers'),
        ),
      ).thenAnswer((_) async => const WebRtcSessionResult(sdp: 'v=0-fail-answer'));
      when(() => harness.callSdk.callAnswer(callId: 'call-fail-1', sdpAnswer: 'v=0-fail-answer'))
          .thenThrow(
        const CoreError(
          code: CoreErrorCode.serviceUnavailable,
          isRetryable: true,
          userHintKey: L10nKeys.errorServiceUnavailable,
        ),
      );

      final container = harness.createContainer();
      addTearDown(container.dispose);
      final notifier = container.read(callControllerProvider.notifier);
      await notifier.receiveIncomingPush(
        callId: 'call-fail-1',
        conversationId: 'conv-fail',
        callerUserId: 'u-alice',
        callerDisplayName: 'Alice',
        mediaKind: CallMediaKind.audio,
        createdAtMs: 1700000001,
        sdpOffer: 'v=0-fail-offer',
      );

      // Act
      await notifier.acceptIncomingCall(withVideo: false);

      // Assert
      final view = container.read(callControllerProvider);
      expect(view.phase, CallUiPhase.incomingRinging);
      expect(view.errorMessage, isNotNull);
      verifyNever(() => harness.callKit.reportCallConnected(callId: any(named: 'callId')));
    });

    test('should ignore ANSWERED_ELSEWHERE for local winning device and end for remote device',
        () async {
      // Arrange
      const session = AuthSessionDto(
        user: UserProfileDto(id: 'u-bob', username: 'bob', displayName: 'Bob'),
        deviceId: 'dev-win-local',
      );
      when(
        () => harness.callSdk.handleIncomingCallPush(
          callId: 'call-ae-1',
          conversationId: 'conv-ae',
          callerUserId: 'u-alice',
          callerDisplayName: 'Alice',
          mediaKind: CallMediaKindDto.audio,
          createdAtMs: 1700001000,
          sdpOffer: 'v=0-ae-offer',
        ),
      ).thenAnswer((_) async {});
      when(() => harness.callSdk.getIceServers()).thenAnswer(
        (_) async => const IceServersConfigDto(ttlSecs: 43200, iceServers: <IceServerDto>[]),
      );
      when(
        () => harness.webRtc.createAnswer(
          callId: 'call-ae-1',
          remoteSdpOffer: 'v=0-ae-offer',
          videoEnabled: false,
          iceServers: any(named: 'iceServers'),
        ),
      ).thenAnswer((_) async => const WebRtcSessionResult(sdp: 'v=0-ae-answer'));
      when(() => harness.callSdk.callAnswer(callId: 'call-ae-1', sdpAnswer: 'v=0-ae-answer'))
          .thenAnswer((_) async {});

      final container = harness.createContainer(initialSession: session);
      addTearDown(container.dispose);
      final sub = container.listen(callControllerProvider, (_, __) {});
      addTearDown(sub.close);

      final notifier = container.read(callControllerProvider.notifier);
      await notifier.receiveIncomingPush(
        callId: 'call-ae-1',
        conversationId: 'conv-ae',
        callerUserId: 'u-alice',
        callerDisplayName: 'Alice',
        mediaKind: CallMediaKind.audio,
        createdAtMs: 1700001000,
        sdpOffer: 'v=0-ae-offer',
      );
      await notifier.acceptIncomingCall(withVideo: false);
      expect(container.read(callControllerProvider).phase, CallUiPhase.active);

      // Act 1: ANSWERED_ELSEWHERE echoing local deviceId -> ignored
      harness.callEvents.add(
        const CallSignalEventDto(
          callId: 'call-ae-1',
          eventType: 'ANSWERED_ELSEWHERE',
          payloadJson: '{"winning_device_id":"dev-win-local"}',
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert 1
      expect(container.read(callControllerProvider).phase, CallUiPhase.active);
      verifyNever(
        () => harness.callKit.endCall(callId: any(named: 'callId'), reason: any(named: 'reason')),
      );

      // Act 2: ANSWERED_ELSEWHERE from another device -> ends call cleanly
      harness.callEvents.add(
        const CallSignalEventDto(
          callId: 'call-ae-1',
          eventType: 'ANSWERED_ELSEWHERE',
          payloadJson: '{"winning_device_id":"dev-other-2"}',
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert 2
      final endedView = container.read(callControllerProvider);
      expect(endedView.phase, CallUiPhase.ended);
      expect(endedView.endReason, 'ANSWERED_ELSEWHERE');
      verify(() => harness.callKit.endCall(callId: 'call-ae-1', reason: 'ANSWERED_ELSEWHERE'))
          .called(1);
    });
  });
}
