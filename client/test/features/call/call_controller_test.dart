import 'dart:async';

import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/call_history_event.dart';
import 'package:chat_client/entities/call/call_notification_prefs.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCallSdk extends Mock implements ChatCallSdk {}

class _MockCallKitBridge extends Mock implements CallKitBridge {}

class _MockAndroidCallBridge extends Mock implements AndroidCallBridge {}

class _MockDesktopNotificationBridge extends Mock implements DesktopNotificationBridge {}

class _MockWebRtcMediaBridge extends Mock implements WebRtcMediaBridge {}

void main() {
  late _MockChatCallSdk callSdk;
  late _MockCallKitBridge callKit;
  late _MockAndroidCallBridge androidCall;
  late _MockDesktopNotificationBridge desktopNotify;
  late _MockWebRtcMediaBridge webRtc;
  late StreamController<CallSignalEventDto> callEventsController;
  late StreamController<CallKitActionEvent> callKitActionsController;
  late StreamController<AndroidCallEvent> androidEventsController;
  late StreamController<DesktopNotificationEvent> desktopEventsController;

  setUpAll(() {
    registerFallbackValue(CallMediaKindDto.audio);
    registerFallbackValue(
      const CallMediaStateDto(
        micMuted: false,
        cameraEnabled: false,
        screenShareActive: false,
        audioFirstFallbackActive: false,
      ),
    );
  });

  setUp(() {
    callSdk = _MockChatCallSdk();
    callKit = _MockCallKitBridge();
    androidCall = _MockAndroidCallBridge();
    desktopNotify = _MockDesktopNotificationBridge();
    webRtc = _MockWebRtcMediaBridge();
    callEventsController = StreamController<CallSignalEventDto>.broadcast();
    callKitActionsController = StreamController<CallKitActionEvent>.broadcast();
    androidEventsController = StreamController<AndroidCallEvent>.broadcast();
    desktopEventsController = StreamController<DesktopNotificationEvent>.broadcast();

    when(() => callSdk.watchCallEvents()).thenAnswer((_) => callEventsController.stream);
    when(
      () => callSdk.updatePushTokens(
        pushToken: any(named: 'pushToken'),
        voipPushToken: any(named: 'voipPushToken'),
      ),
    ).thenAnswer((_) async {});
    when(() => callKit.actions).thenAnswer((_) => callKitActionsController.stream);
    when(() => androidCall.events).thenAnswer((_) => androidEventsController.stream);
    when(() => desktopNotify.events).thenAnswer((_) => desktopEventsController.stream);
    when(
      () => callKit.reportOutgoingCall(
        callId: any(named: 'callId'),
        calleeName: any(named: 'calleeName'),
        hasVideo: any(named: 'hasVideo'),
      ),
    ).thenAnswer((_) async {});
    when(
      () => callKit.reportIncomingCall(
        callId: any(named: 'callId'),
        callerName: any(named: 'callerName'),
        hasVideo: any(named: 'hasVideo'),
      ),
    ).thenAnswer((_) async {});
    when(() => callKit.reportCallConnected(callId: any(named: 'callId'))).thenAnswer((_) async {});
    when(
      () => callKit.endCall(
        callId: any(named: 'callId'),
        reason: any(named: 'reason'),
      ),
    ).thenAnswer((_) async {});
    when(
      () => callKit.setMuted(
        callId: any(named: 'callId'),
        muted: any(named: 'muted'),
      ),
    ).thenAnswer((_) async {});
    when(
      () => callKit.setAudioRoute(
        callId: any(named: 'callId'),
        route: any(named: 'route'),
      ),
    ).thenAnswer((_) async {});
    when(
      () => androidCall.startCallForegroundService(
        callId: any(named: 'callId'),
        hasVideo: any(named: 'hasVideo'),
      ),
    ).thenAnswer((_) async {});
    when(() => androidCall.stopCallForegroundService(callId: any(named: 'callId')))
        .thenAnswer((_) async {});
    when(
      () => androidCall.registerTelecomConnection(
        callId: any(named: 'callId'),
        callerName: any(named: 'callerName'),
        isOutgoing: any(named: 'isOutgoing'),
      ),
    ).thenAnswer((_) async => true);
    when(
      () => androidCall.endTelecomConnection(
        callId: any(named: 'callId'),
        reason: any(named: 'reason'),
      ),
    ).thenAnswer((_) async => true);
    when(
      () => androidCall.showIncomingCallNotification(
        callId: any(named: 'callId'),
        conversationId: any(named: 'conversationId'),
        callerName: any(named: 'callerName'),
        hasVideo: any(named: 'hasVideo'),
        createdAtMs: any(named: 'createdAtMs'),
      ),
    ).thenAnswer((_) async => true);
    when(() => androidCall.dismissIncomingCallNotification(callId: any(named: 'callId')))
        .thenAnswer((_) async => true);
    when(
      () => desktopNotify.notifyIncomingCall(
        callId: any(named: 'callId'),
        conversationId: any(named: 'conversationId'),
        callerName: any(named: 'callerName'),
        hasVideo: any(named: 'hasVideo'),
        activeConversationId: any(named: 'activeConversationId'),
        isAppForeground: any(named: 'isAppForeground'),
        isDndEnabled: any(named: 'isDndEnabled'),
      ),
    ).thenAnswer((_) async => true);
    when(
      () => webRtc.rebindSession(
        fromCallId: any(named: 'fromCallId'),
        toCallId: any(named: 'toCallId'),
      ),
    ).thenAnswer((_) async => true);
    when(() => webRtc.disposeSession(callId: any(named: 'callId'))).thenAnswer((_) async {});
  });

  tearDown(() async {
    await callEventsController.close();
    await callKitActionsController.close();
    await androidEventsController.close();
    await desktopEventsController.close();
  });

  ProviderContainer createContainer() {
    final container = ProviderContainer(
      overrides: [
        chatCallSdkProvider.overrideWithValue(callSdk),
        callKitBridgeProvider.overrideWithValue(callKit),
        androidCallBridgeProvider.overrideWithValue(androidCall),
        desktopNotificationBridgeProvider.overrideWithValue(desktopNotify),
        webRtcMediaBridgeProvider.overrideWithValue(webRtc),
      ],
    );
    addTearDown(container.dispose);
    return container;
  }

  group('CallController lifecycle, Audio-First fallback & ICE restart', () {
    test('should start outgoing video call, rebind session, connect, toggle mic, and hangup',
        () async {
      // Arrange
      when(() => callSdk.getIceServers()).thenAnswer(
        (_) async => const IceServersConfigDto(
          ttlSecs: 43200,
          iceServers: <IceServerDto>[
            IceServerDto(urls: <String>['stun:turn.example.com:3478']),
          ],
        ),
      );
      when(
        () => webRtc.createOffer(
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
        () => callSdk.callStart1to1(
          conversationId: 'conv-1',
          mediaKind: CallMediaKindDto.video,
          sdpOffer: 'v=0-offer',
        ),
      ).thenAnswer((_) async => 'call-100');
      when(
        () => webRtc.setRemoteDescription(
          callId: 'call-100',
          sdp: 'v=0-answer',
          isOffer: false,
        ),
      ).thenAnswer((_) async {});
      when(() => webRtc.setMicMuted(callId: 'call-100', muted: true)).thenAnswer((_) async {});
      when(
        () => callSdk.callUpdateMediaState(
          callId: 'call-100',
          state: any(named: 'state'),
        ),
      ).thenAnswer((_) async {});
      when(() => callSdk.callHangup(callId: 'call-100', reason: 'NORMAL')).thenAnswer((_) async {});

      final container = createContainer();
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
        () => webRtc.rebindSession(
          fromCallId: any(named: 'fromCallId'),
          toCallId: 'call-100',
        ),
      ).called(1);
      verify(
        () => androidCall.registerTelecomConnection(
          callId: 'call-100',
          callerName: 'Bob',
          isOutgoing: true,
        ),
      ).called(1);

      // Act 2: Answer + Connected + Audio-First fallback event
      callEventsController.add(
        const CallSignalEventDto(
          callId: 'call-100',
          eventType: 'ANSWER',
          payloadJson: '{"sdp_answer":"v=0-answer"}',
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(callControllerProvider).phase, CallUiPhase.connecting);

      callEventsController.add(
        const CallSignalEventDto(
          callId: 'call-100',
          eventType: 'CONNECTED',
          payloadJson: '{}',
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(callControllerProvider).phase, CallUiPhase.active);

      callEventsController.add(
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
      verify(() => callKit.setMuted(callId: 'call-100', muted: true)).called(1);

      await container.read(callControllerProvider.notifier).hangup();
      view = container.read(callControllerProvider);
      expect(view.phase, CallUiPhase.ended);
      verify(() => webRtc.disposeSession(callId: 'call-100')).called(1);
      verify(() => androidCall.dismissIncomingCallNotification(callId: 'call-100')).called(1);
      verify(() => androidCall.endTelecomConnection(callId: 'call-100', reason: 'NORMAL'))
          .called(1);
    });

    test('should handle incoming call push, accept with video, and trigger ICE restart', () async {
      // Arrange
      when(
        () => callSdk.handleIncomingCallPush(
          callId: 'call-in-1',
          conversationId: 'conv-2',
          callerUserId: 'u-alice',
          callerDisplayName: 'Alice',
          mediaKind: CallMediaKindDto.video,
          createdAtMs: 1700000000,
          sdpOffer: 'v=0-in-offer',
        ),
      ).thenAnswer((_) async {});
      when(() => callSdk.getIceServers()).thenAnswer(
        (_) async => const IceServersConfigDto(ttlSecs: 43200, iceServers: <IceServerDto>[]),
      );
      when(
        () => webRtc.createAnswer(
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
      when(() => callSdk.callAnswer(callId: 'call-in-1', sdpAnswer: 'v=0-in-answer'))
          .thenAnswer((_) async {});
      when(() => webRtc.createIceRestartOffer(callId: 'call-in-1'))
          .thenAnswer((_) async => 'v=0-restart');
      when(
        () => callSdk.callSendIceRestart(
          callId: 'call-in-1',
          sdp: 'v=0-restart',
          isAnswer: false,
        ),
      ).thenAnswer((_) async {});

      final container = createContainer();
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
        () => androidCall.showIncomingCallNotification(
          callId: 'call-in-1',
          conversationId: 'conv-2',
          callerName: 'Alice',
          hasVideo: true,
          createdAtMs: 1700000000,
        ),
      ).called(1);

      await notifier.acceptIncomingCall(withVideo: true);
      expect(container.read(callControllerProvider).phase, CallUiPhase.connecting);

      await notifier.triggerIceRestart();

      // Assert
      expect(container.read(callControllerProvider).phase, CallUiPhase.reconnecting);
      verify(
        () => callSdk.callSendIceRestart(
          callId: 'call-in-1',
          sdp: 'v=0-restart',
          isAnswer: false,
        ),
      ).called(1);
    });
  });

  group('CallOsEventRouter via CallController (iOS, Android & Desktop EventChannels)', () {
    test('should sync voip_token_updated, handle incoming_push & network_lost_timeout from CallKit',
        () async {
      // Arrange
      when(
        () => callSdk.handleIncomingCallPush(
          callId: 'call-kit-1',
          conversationId: 'conv-kit',
          callerUserId: any(named: 'callerUserId'),
          callerDisplayName: 'Alice iOS',
          mediaKind: CallMediaKindDto.video,
          createdAtMs: 1700005000,
        ),
      ).thenAnswer((_) async {});
      when(() => callSdk.callHangup(callId: 'call-kit-1', reason: 'NETWORK_LOST'))
          .thenAnswer((_) async {});

      final container = createContainer();
      final sub = container.listen(callControllerProvider, (_, __) {});
      addTearDown(sub.close);

      // Act 1: VoIP token updated (non-empty syncs, empty ignored)
      callKitActionsController.add(
        const CallKitActionEvent(
          kind: CallKitActionKind.voipTokenUpdated,
          callId: '',
          voipToken: 'voip-token-hex-123',
        ),
      );
      callKitActionsController.add(
        const CallKitActionEvent(
          kind: CallKitActionKind.voipTokenUpdated,
          callId: '',
          voipToken: '',
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert 1
      verify(() => callSdk.updatePushTokens(voipPushToken: 'voip-token-hex-123')).called(1);

      // Act 2: Incoming push from CallKit -> starts incomingRinging
      callKitActionsController.add(
        const CallKitActionEvent(
          kind: CallKitActionKind.incomingPush,
          callId: 'call-kit-1',
          conversationId: 'conv-kit',
          callerName: 'Alice iOS',
          hasVideo: true,
          createdAtMs: 1700005000,
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(callControllerProvider).phase, CallUiPhase.incomingRinging);

      // Act 3: network_lost_timeout ends call with NETWORK_LOST
      callKitActionsController.add(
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
      verify(() => callSdk.callHangup(callId: 'call-kit-1', reason: 'NETWORK_LOST')).called(1);
    });

    test('should handle Android events and Desktop notification_clicked conversation activation',
        () async {
      // Arrange
      when(
        () => callSdk.handleIncomingCallPush(
          callId: 'call-and-9',
          conversationId: 'conv-and',
          callerUserId: any(named: 'callerUserId'),
          callerDisplayName: 'Bob Android',
          mediaKind: CallMediaKindDto.audio,
          createdAtMs: 1700006000,
        ),
      ).thenAnswer((_) async {});
      when(() => callSdk.callReject(callId: 'call-and-9', reason: 'DECLINED'))
          .thenAnswer((_) async {});

      final container = createContainer();
      final sub = container.listen(callControllerProvider, (_, __) {});
      addTearDown(sub.close);

      // Act 1: Android incoming push -> Desktop decline
      androidEventsController.add(
        const AndroidCallEvent(
          kind: AndroidCallEventKind.incomingPush,
          callId: 'call-and-9',
          conversationId: 'conv-and',
          callerName: 'Bob Android',
          hasVideo: false,
          createdAtMs: 1700006000,
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(callControllerProvider).callId, 'call-and-9');

      desktopEventsController.add(
        const DesktopNotificationEvent(
          kind: DesktopNotificationEventKind.callDeclined,
          callId: 'call-and-9',
        ),
      );
      await Future<void>.delayed(Duration.zero);
      expect(container.read(callControllerProvider).phase, CallUiPhase.ended);
      verify(() => callSdk.callReject(callId: 'call-and-9', reason: 'DECLINED')).called(1);

      // Act 2: Desktop notification_clicked activates target conversation
      desktopEventsController.add(
        const DesktopNotificationEvent(
          kind: DesktopNotificationEventKind.notificationClicked,
          notificationId: 'notif-77',
          conversationId: 'conv-target-77',
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert 2
      expect(container.read(activeConversationIdProvider), 'conv-target-77');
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
