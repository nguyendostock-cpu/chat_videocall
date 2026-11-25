import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/platform_channel_harness.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;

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
      await bridge.startCallForegroundService(
        callId: 'sfu-room-1',
        hasVideo: true,
        callerName: 'Backend Team',
        isGroup: true,
      );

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
          'startCallForegroundService',
        ]),
      );
      expect(recordedArgs['registerTelecomConnection'], <String, Object?>{
        'callId': 'c-and-1',
        'callerName': 'Alice',
        'isOutgoing': true,
      });
      expect(recordedArgs['startCallForegroundService'], <String, Object?>{
        'callId': 'sfu-room-1',
        'hasVideo': true,
        'callerName': 'Backend Team',
        'isGroup': true,
      });
    });

    test('should receive and map events from android_call_events EventChannel', () async {
      // Arrange
      attachMockEventChannel(messenger, eventChannelName);
      final bridge = AndroidCallBridge(isAndroidOverride: true);
      final received = <AndroidCallEvent>[];
      final sub = bridge.events.listen(received.add);
      addTearDown(() async {
        await sub.cancel();
        await bridge.dispose();
      });
      await Future<void>.delayed(Duration.zero);

      // Act
      await emitEventChannelPayload(messenger, eventChannelName, <String, Object?>{
        'type': 'incoming_push',
        'callId': 'c-a1',
        'conversationId': 'conv-a1',
        'caller_user_id': 'u-alice-and',
        'callerName': 'Alice',
        'hasVideo': true,
        'createdAtMs': 1700001000,
        'fullScreenAllowed': true,
      });
      await emitEventChannelPayload(messenger, eventChannelName, <String, Object?>{
        'type': 'call_accepted',
        'callId': 'c-a1',
        'conversationId': 'conv-a1',
      });
      await emitEventChannelPayload(messenger, eventChannelName, <String, Object?>{
        'type': 'telecom_audio_state',
        'callId': 'c-a1',
        'muted': true,
        'route': 8,
      });
      await emitEventChannelPayload(messenger, eventChannelName, <String, Object?>{
        'type': 'telecom_disconnected',
        'callId': 'c-a1',
        'reason': 'remote_ended',
      });
      await emitEventChannelPayload(messenger, eventChannelName, <String, Object?>{
        'type': 'active_call_opened',
        'callId': 'sfu-room-9',
        'isGroup': true,
      });
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(received, hasLength(5));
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
      expect(received[4].kind, AndroidCallEventKind.activeCallOpened);
      expect(received[4].callId, 'sfu-room-9');
      expect(received[4].isGroup, isTrue);
    });

    test('should skip EventChannel subscription on non-Android platforms', () async {
      // Arrange
      final invoked = <String>[];
      messenger.setMockMethodCallHandler(const MethodChannel(eventChannelName), (call) async {
        invoked.add(call.method);
        return null;
      });
      final bridge = AndroidCallBridge(isAndroidOverride: false);
      final sub = bridge.events.listen((_) {});
      addTearDown(() async {
        await sub.cancel();
        await bridge.dispose();
      });
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(invoked, isEmpty);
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
      attachMockEventChannel(messenger, eventChannelName);
      final bridge = DesktopNotificationBridge();
      final received = <DesktopNotificationEvent>[];
      final sub = bridge.events.listen(received.add);
      addTearDown(() async {
        await sub.cancel();
        await bridge.dispose();
      });
      await Future<void>.delayed(Duration.zero);

      // Act
      await emitEventChannelPayload(messenger, eventChannelName, <String, Object?>{
        'type': 'call_accepted',
        'callId': 'c-d1',
        'conversationId': 'conv-d1',
      });
      await emitEventChannelPayload(messenger, eventChannelName, <String, Object?>{
        'type': 'call_declined',
        'callId': 'c-d2',
      });
      await emitEventChannelPayload(messenger, eventChannelName, <String, Object?>{
        'type': 'notification_clicked',
        'notificationId': 'msg-1',
        'conversationId': 'conv-d3',
        'activationToken': 'tok-1',
      });
      await emitEventChannelPayload(messenger, eventChannelName, <String, Object?>{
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
}
