import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/platform_channel_harness.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;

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
      attachMockEventChannel(messenger, callKitEventsName);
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
      await emitEventChannelPayload(messenger, callKitEventsName, <String, Object?>{
        'type': 'voip_token_updated',
        'token': 'voip-hex-99',
      });
      await emitEventChannelPayload(messenger, callKitEventsName, <String, Object?>{
        'type': 'incoming_push',
        'callId': 'c-1',
        'conversationId': 'conv-1',
        'callerUserId': 'u-alice-ios',
        'callerName': 'Alice',
        'hasVideo': true,
        'createdAtMs': 1700002000,
      });
      await emitEventChannelPayload(messenger, callKitEventsName, <String, Object?>{
        'type': 'call_accepted',
        'callId': 'c-1',
      });
      await emitEventChannelPayload(messenger, callKitEventsName, <String, Object?>{
        'type': 'call_muted',
        'callId': 'c-1',
        'muted': true,
      });
      await emitEventChannelPayload(messenger, callKitEventsName, <String, Object?>{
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
