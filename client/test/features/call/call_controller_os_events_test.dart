import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/call_history_event.dart';
import 'package:chat_client/entities/call/call_notification_prefs.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/pending_chat_navigation_provider.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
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

  group('CallController push deduplication & VoIP token sync', () {
    test('should deduplicate WS INCOMING_INVITE replay after push wake and store real SDP offer',
        () async {
      // Arrange
      when(
        () => harness.callSdk.handleIncomingCallPush(
          callId: 'call-wake-1',
          conversationId: 'conv-wake',
          callerUserId: 'u-alice',
          callerDisplayName: 'Alice',
          mediaKind: CallMediaKindDto.audio,
          createdAtMs: 1700002000,
        ),
      ).thenAnswer((_) async {});
      when(() => harness.callSdk.getIceServers()).thenAnswer(
        (_) async => const IceServersConfigDto(ttlSecs: 43200, iceServers: <IceServerDto>[]),
      );
      when(
        () => harness.webRtc.createAnswer(
          callId: 'call-wake-1',
          remoteSdpOffer: 'v=0-real-ws-offer',
          videoEnabled: false,
          iceServers: any(named: 'iceServers'),
        ),
      ).thenAnswer((_) async => const WebRtcSessionResult(sdp: 'v=0-real-answer'));
      when(() => harness.callSdk.callAnswer(callId: 'call-wake-1', sdpAnswer: 'v=0-real-answer'))
          .thenAnswer((_) async {});

      final container = harness.createContainer();
      addTearDown(container.dispose);
      final sub = container.listen(callControllerProvider, (_, __) {});
      addTearDown(sub.close);

      // Act 1: PushKit/FCM wake without SDP
      await container.read(callControllerProvider.notifier).receiveIncomingPush(
            callId: 'call-wake-1',
            conversationId: 'conv-wake',
            callerUserId: 'u-alice',
            callerDisplayName: 'Alice',
            mediaKind: CallMediaKind.audio,
            createdAtMs: 1700002000,
            notifyCallKitIncoming: false,
          );

      // Act 2: Replayed WS INCOMING_INVITE carrying real SDP offer
      harness.callEvents.add(
        const CallSignalEventDto(
          callId: 'call-wake-1',
          eventType: 'INCOMING_INVITE',
          payloadJson: '{"conversation_id":"conv-wake","caller_user_id":"u-alice-real",'
              '"caller_display_name":"Alice Real","sdp_offer":"v=0-real-ws-offer"}',
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert: no duplicate incoming ring on CallKit/Android/Desktop
      verifyNever(
        () => harness.callKit.reportIncomingCall(
          callId: any(named: 'callId'),
          callerName: any(named: 'callerName'),
          hasVideo: any(named: 'hasVideo'),
        ),
      );
      verify(
        () => harness.androidCall.showIncomingCallNotification(
          callId: 'call-wake-1',
          conversationId: 'conv-wake',
          callerName: 'Alice',
          hasVideo: false,
          createdAtMs: 1700002000,
        ),
      ).called(1);
      expect(container.read(callControllerProvider).peerDisplayName, 'Alice Real');
      expect(container.read(callControllerProvider).peerUserId, 'u-alice-real');

      // Act 3: Accept uses replayed real SDP offer
      await container.read(callControllerProvider.notifier).acceptIncomingCall(withVideo: false);

      // Assert 3
      expect(container.read(callControllerProvider).phase, CallUiPhase.active);
      verify(
        () => harness.webRtc.createAnswer(
          callId: 'call-wake-1',
          remoteSdpOffer: 'v=0-real-ws-offer',
          videoEnabled: false,
          iceServers: any(named: 'iceServers'),
        ),
      ).called(1);
    });

    test('should sync cached VoIP push token on authenticated build and login transition',
        () async {
      // Arrange 1: authenticated initial build
      when(harness.callKit.getVoipPushToken).thenAnswer((_) async => 'cached-voip-hex-42');
      const session = AuthSessionDto(
        user: UserProfileDto(id: 'u-ios', username: 'ios', displayName: 'iOS User'),
        deviceId: 'dev-ios-1',
      );
      final authedContainer = harness.createContainer(initialSession: session);
      addTearDown(authedContainer.dispose);
      final authedSub = authedContainer.listen(callControllerProvider, (_, __) {});
      addTearDown(authedSub.close);

      // Act 1
      await Future<void>.delayed(Duration.zero);

      // Assert 1
      verify(harness.callKit.getVoipPushToken).called(1);
      verify(() => harness.callSdk.updatePushTokens(voipPushToken: 'cached-voip-hex-42')).called(1);

      // Arrange 2: unauthenticated build transitioning to logged-in session
      final loginContainer = harness.createContainer(
        extraOverrides: <Override>[
          coreEventsProvider.overrideWith((_) => const Stream<CoreEvent>.empty()),
        ],
      );
      addTearDown(loginContainer.dispose);
      final loginSub = loginContainer.listen(callControllerProvider, (_, __) {});
      addTearDown(loginSub.close);
      await Future<void>.delayed(Duration.zero);
      verifyNever(harness.callKit.getVoipPushToken);

      // Act 2: login transition null -> session
      loginContainer.read(sessionProvider.notifier).setSession(session);
      await Future<void>.delayed(Duration.zero);

      // Assert 2
      verify(harness.callKit.getVoipPushToken).called(1);
      verify(() => harness.callSdk.updatePushTokens(voipPushToken: 'cached-voip-hex-42')).called(1);
    });
  });

  group('CallOsEventRouter via CallController (iOS, Android & Desktop EventChannels)', () {
    test('should sync voip_token_updated, handle incoming_push & network_lost_timeout from CallKit',
        () async {
      // Arrange
      when(
        () => harness.callSdk.handleIncomingCallPush(
          callId: 'call-kit-1',
          conversationId: 'conv-kit',
          callerUserId: 'u-alice-ios',
          callerDisplayName: 'Alice iOS',
          mediaKind: CallMediaKindDto.video,
          createdAtMs: 1700005000,
        ),
      ).thenAnswer((_) async {});
      when(() => harness.callSdk.callHangup(callId: 'call-kit-1', reason: 'NETWORK_LOST'))
          .thenAnswer((_) async {});

      final container = harness.createContainer();
      addTearDown(container.dispose);
      final sub = container.listen(callControllerProvider, (_, __) {});
      addTearDown(sub.close);

      // Act 1: VoIP token updated (non-empty syncs, empty ignored)
      harness.callKitActions.add(
        const CallKitActionEvent(
          kind: CallKitActionKind.voipTokenUpdated,
          callId: '',
          voipToken: 'voip-token-hex-123',
        ),
      );
      harness.callKitActions.add(
        const CallKitActionEvent(
          kind: CallKitActionKind.voipTokenUpdated,
          callId: '',
          voipToken: '',
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert 1
      verify(() => harness.callSdk.updatePushTokens(voipPushToken: 'voip-token-hex-123')).called(1);

      // Act 2: Incoming push from CallKit -> starts incomingRinging with real callerUserId
      harness.callKitActions.add(
        const CallKitActionEvent(
          kind: CallKitActionKind.incomingPush,
          callId: 'call-kit-1',
          conversationId: 'conv-kit',
          callerUserId: 'u-alice-ios',
          callerName: 'Alice iOS',
          hasVideo: true,
          createdAtMs: 1700005000,
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(callControllerProvider).phase, CallUiPhase.incomingRinging);
      expect(container.read(callControllerProvider).peerUserId, 'u-alice-ios');

      // Act 3: network_lost_timeout ends call with NETWORK_LOST
      harness.callKitActions.add(
        const CallKitActionEvent(
          kind: CallKitActionKind.end,
          callId: 'call-kit-1',
          reason: 'NETWORK_LOST',
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert 3
      final view = container.read(callControllerProvider);
      expect(view.phase, CallUiPhase.ended);
      expect(view.endReason, 'NETWORK_LOST');
      verify(() => harness.callSdk.callHangup(callId: 'call-kit-1', reason: 'NETWORK_LOST'))
          .called(1);
    });

    test('should handle Android events and Desktop notification_clicked conversation activation',
        () async {
      // Arrange
      when(
        () => harness.callSdk.handleIncomingCallPush(
          callId: 'call-and-9',
          conversationId: 'conv-and',
          callerUserId: 'u-bob-android',
          callerDisplayName: 'Bob Android',
          mediaKind: CallMediaKindDto.audio,
          createdAtMs: 1700006000,
        ),
      ).thenAnswer((_) async {});
      when(() => harness.callSdk.callReject(callId: 'call-and-9', reason: 'DECLINED'))
          .thenAnswer((_) async {});

      final container = harness.createContainer();
      addTearDown(container.dispose);
      final sub = container.listen(callControllerProvider, (_, __) {});
      addTearDown(sub.close);

      // Act 1: Android incoming push -> Desktop decline
      harness.androidEvents.add(
        const AndroidCallEvent(
          kind: AndroidCallEventKind.incomingPush,
          callId: 'call-and-9',
          conversationId: 'conv-and',
          callerUserId: 'u-bob-android',
          callerName: 'Bob Android',
          hasVideo: false,
          createdAtMs: 1700006000,
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(callControllerProvider).callId, 'call-and-9');
      expect(container.read(callControllerProvider).peerUserId, 'u-bob-android');

      harness.desktopEvents.add(
        const DesktopNotificationEvent(
          kind: DesktopNotificationEventKind.callDeclined,
          callId: 'call-and-9',
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(callControllerProvider).phase, CallUiPhase.ended);
      verify(() => harness.callSdk.callReject(callId: 'call-and-9', reason: 'DECLINED')).called(1);

      // Act 2: Desktop notification_clicked activates target conversation
      harness.desktopEvents.add(
        const DesktopNotificationEvent(
          kind: DesktopNotificationEventKind.notificationClicked,
          notificationId: 'notif-77',
          conversationId: 'conv-target-77',
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert 2
      expect(container.read(activeConversationIdProvider), 'conv-target-77');
      expect(container.read(pendingChatNavigationProvider)?.conversationId, 'conv-target-77');
    });
  });

  group('CallHistoryEventMeta parser', () {
    test('should parse JSON and delimited MESSAGE_TYPE_CALL_EVENT payloads safely', () {
      // Arrange & Act
      final completed = CallHistoryEventMeta.parse(
        '{"outcome":"completed","duration_secs":125,"media_kind":"VIDEO"}',
      );
      final missed = CallHistoryEventMeta.parse('MISSED:AUDIO');
      final canceled = CallHistoryEventMeta.parse('{"status":"canceled"}');
      final rejected = CallHistoryEventMeta.parse('DECLINED');
      final malformed = CallHistoryEventMeta.parse('{broken-json');

      // Assert
      expect(completed.outcome, CallHistoryOutcome.completed);
      expect(completed.mediaKind, CallMediaKind.video);
      expect(completed.durationSecs, 125);
      expect(completed.formatSummary(), 'Cuộc gọi · 02:05');
      expect(
        completed.formatSummary(locale: L10nKeys.localeEn),
        'Call · 02:05',
      );
      expect(missed.outcome, CallHistoryOutcome.missed);
      expect(canceled.outcome, CallHistoryOutcome.canceled);
      expect(rejected.outcome, CallHistoryOutcome.rejected);
      expect(malformed.outcome, CallHistoryOutcome.missed);
    });
  });
}
