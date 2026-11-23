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

    tearDown(() {
      messenger.setMockMethodCallHandler(channel, null);
    });

    test('should query Full-Screen Intent, Battery Optimization, and open settings', () async {
      // Arrange
      final invoked = <String>[];
      messenger.setMockMethodCallHandler(channel, (call) async {
        invoked.add(call.method);
        return switch (call.method) {
          'hasPostNotificationsPermission' => true,
          'canUseFullScreenIntent' => false,
          'isIgnoringBatteryOptimizations' => false,
          _ => null,
        };
      });
      final bridge = AndroidCallBridge(isAndroidOverride: true);

      // Act
      final health = await bridge.checkPermissionHealth();
      await bridge.openFullScreenIntentSettings();
      await bridge.openBatterySettings();

      // Assert
      expect(health.hasPostNotifications, isTrue);
      expect(health.canUseFullScreenIntent, isFalse);
      expect(health.isIgnoringBatteryOptimizations, isFalse);
      expect(health.allGranted, isFalse);
      expect(invoked, containsAll(<String>['openFullScreenIntentSettings', 'openBatterySettings']));
    });
  });

  group('DesktopNotificationBridge active room & DND guards', () {
    const channel = MethodChannel('chat.videocall/desktop_notify');

    tearDown(() {
      messenger.setMockMethodCallHandler(channel, null);
    });

    test('should suppress notification when room is active in foreground or DND is enabled',
        () async {
      // Arrange
      final invoked = <String>[];
      messenger.setMockMethodCallHandler(channel, (call) async {
        invoked.add(call.method);
        return null;
      });
      final bridge = DesktopNotificationBridge();

      // Act: suppressed because active room is in foreground
      final shownActive = await bridge.notifyIncomingMessage(
        conversationId: 'conv-1',
        title: 'Alice',
        body: 'Hi',
        activeConversationId: 'conv-1',
        isAppForeground: true,
        isDndEnabled: false,
      );

      // Act: suppressed because DND is enabled
      final shownDnd = await bridge.notifyIncomingMessage(
        conversationId: 'conv-2',
        title: 'Bob',
        body: 'Hi',
        activeConversationId: 'conv-1',
        isAppForeground: true,
        isDndEnabled: true,
      );

      // Act: allowed when different room and DND is off
      final shownOtherRoom = await bridge.notifyIncomingMessage(
        conversationId: 'conv-2',
        title: 'Bob',
        body: 'Hi',
        activeConversationId: 'conv-1',
        isAppForeground: true,
        isDndEnabled: false,
      );

      // Assert
      expect(shownActive, isFalse);
      expect(shownDnd, isFalse);
      expect(shownOtherRoom, isTrue);
      expect(invoked, <String>['showMessageNotification']);
    });
  });

  group('CallKitBridge & WebRtcMediaBridge', () {
    test('should forward CallKit actions and parse WebRTC native Texture IDs', () async {
      // Arrange
      const callKitChannel = MethodChannel('chat.videocall/callkit');
      const webRtcChannel = MethodChannel('chat.videocall/webrtc_media');
      messenger.setMockMethodCallHandler(callKitChannel, (call) async => null);
      messenger.setMockMethodCallHandler(webRtcChannel, (call) async {
        if (call.method == 'createOffer') {
          return <String, Object?>{
            'sdp': 'v=0-offer',
            'localTextureId': 7,
            'remoteTextureId': 8,
          };
        }
        return null;
      });
      addTearDown(() {
        messenger.setMockMethodCallHandler(callKitChannel, null);
        messenger.setMockMethodCallHandler(webRtcChannel, null);
      });

      final callKit = CallKitBridge();
      addTearDown(callKit.dispose);
      final webRtc = WebRtcMediaBridge();

      final events = <CallKitActionEvent>[];
      final sub = callKit.actions.listen(events.add);
      addTearDown(sub.cancel);

      // Act
      final offer = await webRtc.createOffer(
        callId: 'c-1',
        videoEnabled: true,
        iceServers: const <Map<String, Object?>>[],
      );
      await messenger.handlePlatformMessage(
        'chat.videocall/callkit',
        const StandardMethodCodec().encodeMethodCall(
          const MethodCall('onAnswer', <String, Object?>{'callId': 'c-1'}),
        ),
        (_) {},
      );
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(offer.sdp, 'v=0-offer');
      expect(offer.localTextureId, 7);
      expect(offer.remoteTextureId, 8);
      expect(events.single.kind, CallKitActionKind.answer);
      expect(events.single.callId, 'c-1');
    });
  });
}
