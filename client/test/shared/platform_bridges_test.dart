import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;

  Future<void> emitEventChannelPayload(String channelName, Object? payload) async {
    await messenger.handlePlatformMessage(
      channelName,
      const StandardMethodCodec().encodeSuccessEnvelope(payload),
      (_) {},
    );
  }

  void attachMockEventChannel(String channelName) {
    messenger.setMockMethodCallHandler(MethodChannel(channelName), (call) async {
      return null;
    });
  }

  group('PlatformStoragePaths Android MethodChannel (LOW-G3-R2-01)', () {
    const channel = MethodChannel('chat.videocall/platform_storage');

    tearDown(() {
      messenger.setMockMethodCallHandler(channel, null);
    });

    test('should resolve Android filesDir via chat.videocall/platform_storage channel', () async {
      // Arrange
      messenger.setMockMethodCallHandler(channel, (call) async {
        expect(call.method, 'getAppFilesDir');
        return '/data/user/0/com.example.chat/files';
      });

      // Act
      final paths = await resolveAppStoragePaths(
        platformOverride: ClientPlatform.android,
        ensureDirectoriesExist: false,
      );

      // Assert
      expect(paths.dbDirPath, '/data/user/0/com.example.chat/files/chat_videocall/db');
      expect(
        paths.mediaCacheDirPath,
        '/data/user/0/com.example.chat/files/chat_videocall/media_cache',
      );
    });

    test('should safely fallback on MissingPluginException', () async {
      // Arrange
      messenger.setMockMethodCallHandler(channel, null);

      // Act
      final paths = await resolveAppStoragePaths(
        platformOverride: ClientPlatform.android,
        environmentOverride: const <String, String>{},
        tempDirPathOverride: '/data/local/tmp',
        ensureDirectoriesExist: false,
      );

      // Assert
      expect(paths.dbDirPath, '/data/local/tmp/chat_videocall/db');
    });
  });

  group('AndroidCallBridge', () {
    const channel = MethodChannel('chat.videocall/android_call');
    const eventChannelName = 'chat.videocall/android_call_events';

    tearDown(() {
      messenger.setMockMethodCallHandler(channel, null);
      messenger.setMockMethodCallHandler(const MethodChannel(eventChannelName), null);
    });

    test('should query hasNotificationPermission, Full-Screen Intent, Battery, Telecom & notify',
        () async {
      // Arrange
      final invoked = <String>[];
      final recordedArgs = <String, Object?>{};
      messenger.setMockMethodCallHandler(channel, (call) async {
        invoked.add(call.method);
        recordedArgs[call.method] = call.arguments;
        return switch (call.method) {
          'hasNotificationPermission' => true,
          'canUseFullScreenIntent' => false,
          'isIgnoringBatteryOptimizations' => false,
          'registerTelecomConnection' => true,
          'endTelecomConnection' => true,
          'showIncomingCallNotification' => true,
          'dismissIncomingCallNotification' => true,
          _ => null,
        };
      });
      final bridge = AndroidCallBridge(isAndroidOverride: true);
      addTearDown(bridge.dispose);

      // Act
      final health = await bridge.checkPermissionHealth();
      await bridge.openFullScreenIntentSettings();
      await bridge.openBatterySettings();
      final registered = await bridge.registerTelecomConnection(
        callId: 'c-and-1',
        callerName: 'Alice',
        isOutgoing: true,
      );
      final shown = await bridge.showIncomingCallNotification(
        callId: 'c-and-2',
        conversationId: 'conv-2',
        callerName: 'Bob',
        hasVideo: true,
        createdAtMs: 1700000123,
      );
      final dismissed = await bridge.dismissIncomingCallNotification(callId: 'c-and-2');
      final ended = await bridge.endTelecomConnection(callId: 'c-and-1');

      // Assert
      expect(health.hasPostNotifications, isTrue);
      expect(health.canUseFullScreenIntent, isFalse);
      expect(health.isIgnoringBatteryOptimizations, isFalse);
      expect(health.allGranted, isFalse);
      expect(registered, isTrue);
      expect(shown, isTrue);
      expect(dismissed, isTrue);
      expect(ended, isTrue);
      expect(
        invoked,
        containsAll(<String>[
          'hasNotificationPermission',
          'openFullScreenIntentSettings',
          'openBatterySettings',
          'registerTelecomConnection',
          'showIncomingCallNotification',
          'dismissIncomingCallNotification',
          'endTelecomConnection',
        ]),
      );
      expect(recordedArgs['registerTelecomConnection'], <String, Object?>{
        'callId': 'c-and-1',
        'callerName': 'Alice',
        'isOutgoing': true,
      });
    });

    test('should receive and map events from android_call_events EventChannel', () async {
      // Arrange
      attachMockEventChannel(eventChannelName);
      final bridge = AndroidCallBridge(isAndroidOverride: true);
      final received = <AndroidCallEvent>[];
      final sub = bridge.events.listen(received.add);
      addTearDown(() async {
        await sub.cancel();
        await bridge.dispose();
      });
      await Future<void>.delayed(Duration.zero);

      // Act
      await emitEventChannelPayload(eventChannelName, <String, Object?>{
        'type': 'incoming_push',
        'callId': 'c-a1',
        'conversationId': 'conv-a1',
        'caller_user_id': 'u-alice-and',
        'callerName': 'Alice',
        'hasVideo': true,
        'createdAtMs': 1700001000,
        'fullScreenAllowed': true,
      });
      await emitEventChannelPayload(eventChannelName, <String, Object?>{
        'type': 'call_accepted',
        'callId': 'c-a1',
        'conversationId': 'conv-a1',
      });
      await emitEventChannelPayload(eventChannelName, <String, Object?>{
        'type': 'telecom_audio_state',
        'callId': 'c-a1',
        'muted': true,
        'route': 8,
      });
      await emitEventChannelPayload(eventChannelName, <String, Object?>{
        'type': 'telecom_disconnected',
        'callId': 'c-a1',
        'reason': 'remote_ended',
      });
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(received, hasLength(4));
      expect(received[0].kind, AndroidCallEventKind.incomingPush);
      expect(received[0].callerUserId, 'u-alice-and');
      expect(received[0].callerName, 'Alice');
      expect(received[0].hasVideo, isTrue);
      expect(received[1].kind, AndroidCallEventKind.callAccepted);
      expect(received[2].kind, AndroidCallEventKind.telecomAudioState);
      expect(received[2].muted, isTrue);
      expect(received[2].audioRoute, 'speaker');
      expect(received[3].kind, AndroidCallEventKind.telecomDisconnected);
      expect(received[3].reason, 'remote_ended');
    });
  });

  group('DesktopNotificationBridge active room, DND guards & EventChannel', () {
    const channel = MethodChannel('chat.videocall/desktop_notify');
    const eventChannelName = 'chat.videocall/desktop_notify_events';

    tearDown(() {
      messenger.setMockMethodCallHandler(channel, null);
      messenger.setMockMethodCallHandler(const MethodChannel(eventChannelName), null);
    });

    test('should suppress notification when room is active in foreground or DND is enabled',
        () async {
      // Arrange
      final invoked = <String>[];
      final recordedArgs = <String, Object?>{};
      messenger.setMockMethodCallHandler(channel, (call) async {
        invoked.add(call.method);
        recordedArgs[call.method] = call.arguments;
        return null;
      });
      final bridge = DesktopNotificationBridge();
      addTearDown(bridge.dispose);

      // Act
      final shownActive = await bridge.notifyIncomingMessage(
        conversationId: 'conv-1',
        title: 'Alice',
        body: 'Hi',
        activeConversationId: 'conv-1',
        isAppForeground: true,
        isDndEnabled: false,
      );
      final shownDnd = await bridge.notifyIncomingMessage(
        conversationId: 'conv-2',
        title: 'Bob',
        body: 'Hi',
        activeConversationId: 'conv-1',
        isAppForeground: true,
        isDndEnabled: true,
      );
      final shownOtherRoom = await bridge.notifyIncomingMessage(
        conversationId: 'conv-2',
        title: 'Bob',
        body: 'Hi',
        activeConversationId: 'conv-1',
        isAppForeground: true,
        isDndEnabled: false,
      );
      await bridge.activateWindow(activationToken: 'xdg-token-42');

      // Assert
      expect(shownActive, isFalse);
      expect(shownDnd, isFalse);
      expect(shownOtherRoom, isTrue);
      expect(invoked, <String>['showMessageNotification', 'activateWindow']);
      expect(recordedArgs['activateWindow'], <String, Object?>{'activationToken': 'xdg-token-42'});
    });

    test('should receive and map events from desktop_notify_events EventChannel', () async {
      // Arrange
      attachMockEventChannel(eventChannelName);
      final bridge = DesktopNotificationBridge();
      final received = <DesktopNotificationEvent>[];
      final sub = bridge.events.listen(received.add);
      addTearDown(() async {
        await sub.cancel();
        await bridge.dispose();
      });
      await Future<void>.delayed(Duration.zero);

      // Act
      await emitEventChannelPayload(eventChannelName, <String, Object?>{
        'type': 'call_accepted',
        'callId': 'c-d1',
        'conversationId': 'conv-d1',
      });
      await emitEventChannelPayload(eventChannelName, <String, Object?>{
        'type': 'call_declined',
        'callId': 'c-d2',
      });
      await emitEventChannelPayload(eventChannelName, <String, Object?>{
        'type': 'notification_clicked',
        'notificationId': 'msg-1',
        'conversationId': 'conv-d3',
        'activationToken': 'tok-1',
      });
      await emitEventChannelPayload(eventChannelName, <String, Object?>{
        'type': 'notification_closed',
        'notificationId': 'msg-1',
      });
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(received, hasLength(4));
      expect(received[0].kind, DesktopNotificationEventKind.callAccepted);
      expect(received[0].callId, 'c-d1');
      expect(received[1].kind, DesktopNotificationEventKind.callDeclined);
      expect(received[1].callId, 'c-d2');
      expect(received[2].kind, DesktopNotificationEventKind.notificationClicked);
      expect(received[2].conversationId, 'conv-d3');
      expect(received[2].activationToken, 'tok-1');
      expect(received[3].kind, DesktopNotificationEventKind.notificationClosed);
      expect(received[3].notificationId, 'msg-1');
    });
  });

  group('CallKitBridge & WebRtcMediaBridge contracts', () {
    const callKitChannel = MethodChannel('chat.videocall/callkit');
    const callKitEventsName = 'chat.videocall/callkit_events';
    const webRtcChannel = MethodChannel('chat.videocall/webrtc_media');

    tearDown(() {
      messenger.setMockMethodCallHandler(callKitChannel, null);
      messenger.setMockMethodCallHandler(const MethodChannel(callKitEventsName), null);
      messenger.setMockMethodCallHandler(webRtcChannel, null);
    });

    test('should invoke startOutgoingCall, markCallConnected, setMuted & getVoipPushToken',
        () async {
      // Arrange
      final invoked = <String>[];
      final argsByMethod = <String, Object?>{};
      messenger.setMockMethodCallHandler(callKitChannel, (call) async {
        invoked.add(call.method);
        argsByMethod[call.method] = call.arguments;
        if (call.method == 'getVoipPushToken') {
          return 'apns-voip-hex-01';
        }
        return true;
      });
      final callKit = CallKitBridge();
      addTearDown(callKit.dispose);

      // Act
      await callKit.reportOutgoingCall(
        callId: 'c-ios-1',
        calleeName: 'Bob',
        hasVideo: true,
      );
      await callKit.reportCallConnected(callId: 'c-ios-1');
      await callKit.setMuted(callId: 'c-ios-1', muted: true);
      final token = await callKit.getVoipPushToken();

      // Assert
      expect(invoked, <String>[
        'startOutgoingCall',
        'markCallConnected',
        'setMuted',
        'getVoipPushToken',
      ]);
      expect(argsByMethod['startOutgoingCall'], <String, Object?>{
        'callId': 'c-ios-1',
        'calleeName': 'Bob',
        'hasVideo': true,
      });
      expect(argsByMethod['markCallConnected'], <String, Object?>{'callId': 'c-ios-1'});
      expect(argsByMethod['setMuted'], <String, Object?>{'callId': 'c-ios-1', 'muted': true});
      expect(token, 'apns-voip-hex-01');
    });

    test('should map callkit_events EventChannel and keep legacy MethodCall fallback', () async {
      // Arrange
      attachMockEventChannel(callKitEventsName);
      messenger.setMockMethodCallHandler(callKitChannel, (call) async => null);
      final callKit = CallKitBridge();
      final events = <CallKitActionEvent>[];
      final sub = callKit.actions.listen(events.add);
      addTearDown(() async {
        await sub.cancel();
        await callKit.dispose();
      });
      await Future<void>.delayed(Duration.zero);

      // Act: Swift EventChannel payloads + legacy MethodCall fallback
      await emitEventChannelPayload(callKitEventsName, <String, Object?>{
        'type': 'voip_token_updated',
        'token': 'voip-hex-99',
      });
      await emitEventChannelPayload(callKitEventsName, <String, Object?>{
        'type': 'incoming_push',
        'callId': 'c-1',
        'conversationId': 'conv-1',
        'callerUserId': 'u-alice-ios',
        'callerName': 'Alice',
        'hasVideo': true,
        'createdAtMs': 1700002000,
      });
      await emitEventChannelPayload(callKitEventsName, <String, Object?>{
        'type': 'call_accepted',
        'callId': 'c-1',
      });
      await emitEventChannelPayload(callKitEventsName, <String, Object?>{
        'type': 'call_muted',
        'callId': 'c-1',
        'muted': true,
      });
      await emitEventChannelPayload(callKitEventsName, <String, Object?>{
        'type': 'network_lost_timeout',
        'callId': 'c-1',
      });
      await messenger.handlePlatformMessage(
        'chat.videocall/callkit',
        const StandardMethodCodec().encodeMethodCall(
          const MethodCall('onAnswer', <String, Object?>{'callId': 'c-legacy'}),
        ),
        (_) {},
      );
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(events, hasLength(6));
      expect(events[0].kind, CallKitActionKind.voipTokenUpdated);
      expect(events[0].voipToken, 'voip-hex-99');
      expect(events[1].kind, CallKitActionKind.incomingPush);
      expect(events[1].conversationId, 'conv-1');
      expect(events[1].callerUserId, 'u-alice-ios');
      expect(events[1].callerName, 'Alice');
      expect(events[1].hasVideo, isTrue);
      expect(events[1].createdAtMs, 1700002000);
      expect(events[2].kind, CallKitActionKind.answer);
      expect(events[3].kind, CallKitActionKind.muteToggled);
      expect(events[3].muted, isTrue);
      expect(events[4].kind, CallKitActionKind.end);
      expect(events[4].reason, 'NETWORK_LOST');
      expect(events[5].kind, CallKitActionKind.answer);
      expect(events[5].callId, 'c-legacy');
    });

    test('should support createRendererTexture, disposeRendererTexture, rebindSession & DTLS SDP',
        () async {
      // Arrange
      final invoked = <String>[];
      messenger.setMockMethodCallHandler(webRtcChannel, (call) async {
        invoked.add(call.method);
        return switch (call.method) {
          'createOffer' => <String, Object?>{
              'sdp': 'v=0-offer',
              'localTextureId': 7,
              'remoteTextureId': 8,
            },
          'createRendererTexture' => 42,
          'disposeRendererTexture' => true,
          'rebindSession' => true,
          _ => null,
        };
      });
      final webRtc = WebRtcMediaBridge();

      // Act
      final offer = await webRtc.createOffer(
        callId: 'outgoing-1',
        videoEnabled: true,
        iceServers: const <Map<String, Object?>>[],
      );
      final rebound = await webRtc.rebindSession(fromCallId: 'outgoing-1', toCallId: 'c-real-1');
      final texId = await webRtc.createRendererTexture(width: 1280, height: 720);
      final disposed = await webRtc.disposeRendererTexture(textureId: 42);

      // Assert native contract calls
      expect(offer.sdp, 'v=0-offer');
      expect(offer.localTextureId, 7);
      expect(offer.remoteTextureId, 8);
      expect(rebound, isTrue);
      expect(texId, 42);
      expect(disposed, isTrue);
      expect(invoked, <String>[
        'createOffer',
        'rebindSession',
        'createRendererTexture',
        'disposeRendererTexture',
      ]);

      // Act & Assert fallback SDP when no native plugin is attached
      messenger.setMockMethodCallHandler(webRtcChannel, null);
      final fallbackOffer = await webRtc.createOffer(
        callId: 'c-fallback',
        videoEnabled: false,
        iceServers: const <Map<String, Object?>>[],
      );
      expect(fallbackOffer.sdp, contains('v=0'));
      expect(fallbackOffer.sdp, contains('a=fingerprint:sha-256 '));
      expect(fallbackOffer.sdp, contains('m=audio 9 UDP/TLS/RTP/SAVPF 111'));
      expect(
        fallbackOffer.sdp,
        contains(
          'a=fmtp:111 minptime=10;ptime=20;useinbandfec=1;usedtx=1;'
          'stereo=0;sprop-stereo=0;maxaveragebitrate=24000',
        ),
      );
    });
  });
}
