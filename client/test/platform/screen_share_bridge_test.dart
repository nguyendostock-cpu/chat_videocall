import 'package:chat_client/shared/platform/screen_share_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
  const shareChannel = MethodChannel('chat.videocall/screen_share');
  const shareEventsName = 'chat.videocall/screen_share_events';
  const webRtcChannel = MethodChannel('chat.videocall/webrtc_media');

  Future<void> emitShareEvent(Object? payload) async {
    await messenger.handlePlatformMessage(
      shareEventsName,
      const StandardMethodCodec().encodeSuccessEnvelope(payload),
      (_) {},
    );
  }

  tearDown(() {
    messenger.setMockMethodCallHandler(shareChannel, null);
    messenger.setMockMethodCallHandler(const MethodChannel(shareEventsName), null);
    messenger.setMockMethodCallHandler(webRtcChannel, null);
  });

  group('ScreenShareBridge 5-OS contract', () {
    test('macOS TCC preflightPermission, openSystemSettings (Map & bool) and restartApp', () async {
      // Arrange
      final invoked = <String>[];
      messenger.setMockMethodCallHandler(shareChannel, (call) async {
        invoked.add(call.method);
        return switch (call.method) {
          'preflightPermission' => <String, Object?>{
              'granted': false,
              'requiresRestart': true,
              'canOpenSettings': true,
              'platform': 'macos',
              'errorCode': 'MACOS_TCC_DENIED',
            },
          'openSystemSettings' => <String, Object?>{
              'opened': true,
              'requiresRestart': true,
            },
          'restartApp' => true,
          _ => null,
        };
      });
      final bridge = ScreenShareBridge(platformOverride: TargetPlatform.macOS);
      addTearDown(bridge.dispose);

      // Act
      final preflight = await bridge.preflightPermission();
      final opened = await bridge.openSystemSettings();
      final restarted = await bridge.restartApp();

      // Assert
      expect(preflight.granted, isFalse);
      expect(preflight.requiresRestart, isTrue);
      expect(preflight.errorCode, 'MACOS_TCC_DENIED');
      expect(opened, isTrue);
      expect(restarted, isTrue);
      expect(invoked, <String>['preflightPermission', 'openSystemSettings', 'restartApp']);
    });

    test('Windows WGC listSources parses % DPI and startScreenShare clamps fps & kbps', () async {
      // Arrange
      Map<Object?, Object?>? capturedStartArgs;
      messenger.setMockMethodCallHandler(shareChannel, (call) async {
        if (call.method == 'listSources') {
          return <Map<String, Object?>>[
            <String, Object?>{
              'sourceId': 'display-0',
              'title': 'Màn hình 1',
              'isWindow': false,
              'width': 2560,
              'height': 1440,
              'dpiScalePercent': 150,
              'isPrimary': true,
            },
            <String, Object?>{
              'id': 'win-vscode',
              'title': 'Visual Studio Code',
              'kind': 'window',
              'width': 1920,
              'height': 1080,
              'dpi_scale_pct': 100,
            },
          ];
        }
        if (call.method == 'startScreenShare') {
          capturedStartArgs = call.arguments as Map<Object?, Object?>;
          return <String, Object?>{
            'textureId': 77,
            'sourceId': 'display-0',
            'title': 'Màn hình 1',
            'width': 2560,
            'height': 1440,
            'dpiScalePercent': 150,
            'fps': 15,
            'bitrateKbps': 800,
          };
        }
        if (call.method == 'stopScreenShare') {
          return true;
        }
        return null;
      });
      final bridge = ScreenShareBridge(platformOverride: TargetPlatform.windows);
      addTearDown(bridge.dispose);

      // Act
      final sources = await bridge.listSources();
      final started = await bridge.startScreenShare(
        sourceId: 'display-0',
        callId: 'c-win-1',
        roomId: 'room-1',
        targetFps: 60,
        targetBitrateKbps: 2500,
      );
      final stopped = await bridge.stopScreenShare(sourceId: 'display-0', textureId: 77);

      // Assert
      expect(sources, hasLength(2));
      expect(sources[0].dpiScalePercent, 150);
      expect(sources[0].isWindow, isFalse);
      expect(sources[1].sourceId, 'win-vscode');
      expect(sources[1].isWindow, isTrue);
      expect(sources[1].dpiScalePercent, 100);

      expect(capturedStartArgs?['contentHint'], 'detail');
      expect(capturedStartArgs?['targetFps'], 15);
      expect(capturedStartArgs?['targetBitrateKbps'], 800);
      expect(started?.textureId, 77);
      expect(started?.dpiScalePercent, 150);
      expect(stopped, isTrue);
    });

    test('Linux Wayland handles awaitingPortal, portal_canceled, portal_missing & source_closed',
        () async {
      // Arrange
      messenger.setMockMethodCallHandler(const MethodChannel(shareEventsName), (_) async => null);
      messenger.setMockMethodCallHandler(shareChannel, (call) async {
        if (call.method == 'startScreenShare') {
          return <String, Object?>{'sourceId': '', 'awaitingPortal': true};
        }
        return null;
      });
      final bridge = ScreenShareBridge(platformOverride: TargetPlatform.linux);
      final events = <ScreenShareNativeEvent>[];
      final sub = bridge.events.listen(events.add);
      addTearDown(() async {
        await sub.cancel();
        await bridge.dispose();
      });
      await Future<void>.delayed(Duration.zero);

      // Act
      final start = await bridge.startScreenShare(roomId: 'room-wayland');
      await emitShareEvent(<String, Object?>{
        'type': 'screen_share_started',
        'sourceId': 'wayland:pw-1',
        'title': 'Desktop 1',
        'textureId': 91,
        'width': 1920,
        'height': 1080,
        'dpiScalePercent': 100,
      });
      await emitShareEvent(<String, Object?>{
        'type': 'screen_share_stopped',
        'reason': 'source_closed',
        'sourceId': 'wayland:pw-1',
        'textureId': 91,
      });
      await emitShareEvent(<String, Object?>{'type': 'portal_canceled', 'reason': 'user_canceled'});
      await emitShareEvent(<String, Object?>{
        'type': 'portal_missing',
        'errorCode': 'LINUX_PORTAL_UNAVAILABLE',
        'missingPackages': <String>['pipewire', 'xdg-desktop-portal'],
        'installCommand': 'sudo apt install pipewire xdg-desktop-portal',
      });
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(start?.awaitingPortal, isTrue);
      expect(events, hasLength(4));
      expect(events[0].kind, ScreenShareNativeEventKind.started);
      expect(events[0].textureId, 91);
      expect(events[1].kind, ScreenShareNativeEventKind.stopped);
      expect(events[1].reason, 'source_closed');
      expect(events[2].kind, ScreenShareNativeEventKind.portalCanceled);
      expect(events[3].kind, ScreenShareNativeEventKind.portalMissing);
      expect(events[3].missingPackages, contains('pipewire'));
    });

    test('Android mediaProjection & iOS ReplayKit requestPermission and multi-texture pool',
        () async {
      // Arrange
      var nextTex = 100;
      Map<Object?, Object?>? capturedStartArgs;
      messenger.setMockMethodCallHandler(shareChannel, (call) async {
        if (call.method == 'requestPermission') return <String, Object?>{'granted': true};
        if (call.method == 'startScreenShare') {
          capturedStartArgs = call.arguments as Map<Object?, Object?>?;
          return <String, Object?>{'textureId': 55, 'sourceId': 'android-display', 'fps': 10};
        }
        return null;
      });
      messenger.setMockMethodCallHandler(webRtcChannel, (call) async {
        if (call.method == 'createRendererTexture') return nextTex++;
        if (call.method == 'disposeRendererTexture') return true;
        return null;
      });
      final androidBridge = ScreenShareBridge(platformOverride: TargetPlatform.android);
      final iosBridge = ScreenShareBridge(platformOverride: TargetPlatform.iOS);
      final webRtc = WebRtcMediaBridge();
      addTearDown(() async {
        await androidBridge.dispose();
        await iosBridge.dispose();
      });

      // Act
      final androidOk = await androidBridge.requestPermission(callId: 'c-and', roomId: 'r-1');
      final iosOk = await iosBridge.requestPermission(callId: 'c-ios', roomId: 'r-1');
      final started = await androidBridge.startScreenShare(targetFps: 1, targetBitrateKbps: 10);
      final pool = await webRtc.createMultiRendererTextures(count: 3, width: 5000, height: 0);
      await webRtc.disposeRendererTextures(pool);

      // Assert
      expect(androidOk, isTrue);
      expect(iosOk, isTrue);
      expect(capturedStartArgs?['contentHint'], 'detail');
      expect(capturedStartArgs?['targetFps'], 5);
      expect(capturedStartArgs?['targetBitrateKbps'], 200);
      expect(started?.fps, 10);
      expect(started?.bitrateKbps, 200);
      expect(pool, <int>[100, 101, 102]);
    });
  });
}
