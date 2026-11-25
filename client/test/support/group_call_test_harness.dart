import 'dart:async';

import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/screen_share_controller.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/screen_share_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:mocktail/mocktail.dart';

class MockSfuCallGateway extends Mock implements SfuCallGateway {}

class MockGroupWebRtcBridge extends Mock implements WebRtcMediaBridge {}

class MockGroupCallKitBridge extends Mock implements CallKitBridge {}

class MockGroupAndroidBridge extends Mock implements AndroidCallBridge {}

class MockScreenShareBridge extends Mock implements ScreenShareBridge {}

class MockGroupCoreSdk extends Mock implements ChatCoreSdk {}

/// Shared test harness for `GroupCallController` and `ScreenShareController` unit tests.
class GroupCallTestHarness {
  GroupCallTestHarness()
      : gateway = MockSfuCallGateway(),
        webRtc = MockGroupWebRtcBridge(),
        callKit = MockGroupCallKitBridge(),
        androidCall = MockGroupAndroidBridge(),
        screenShareBridge = MockScreenShareBridge(),
        coreSdk = MockGroupCoreSdk(),
        sfuEvents = StreamController<SfuEventEnvelope>.broadcast(),
        coreEvents = StreamController<CoreEvent>.broadcast(),
        shareEvents = StreamController<ScreenShareNativeEvent>.broadcast() {
    _stubDefaults();
  }

  final MockSfuCallGateway gateway;
  final MockGroupWebRtcBridge webRtc;
  final MockGroupCallKitBridge callKit;
  final MockGroupAndroidBridge androidCall;
  final MockScreenShareBridge screenShareBridge;
  final MockGroupCoreSdk coreSdk;
  final StreamController<SfuEventEnvelope> sfuEvents;
  final StreamController<CoreEvent> coreEvents;
  final StreamController<ScreenShareNativeEvent> shareEvents;

  void _stubDefaults() {
    when(gateway.watchSfuEvents).thenAnswer((_) => sfuEvents.stream);
    when(() => coreSdk.events).thenAnswer((_) => coreEvents.stream);
    when(() => screenShareBridge.events).thenAnswer((_) => shareEvents.stream);
    when(() => screenShareBridge.targetPlatform).thenReturn(TargetPlatform.windows);
    var nextTex = 10;
    when(
      () => webRtc.createRendererTexture(width: any(named: 'width'), height: any(named: 'height')),
    ).thenAnswer((_) async => nextTex++);
    when(() => webRtc.disposeRendererTexture(textureId: any(named: 'textureId')))
        .thenAnswer((_) async => true);
    when(() => webRtc.disposeRendererTextures(any())).thenAnswer((_) async {});
    when(() => webRtc.disposeSession(callId: any(named: 'callId'))).thenAnswer((_) async {});
    when(
      () => webRtc.rebindSession(
        fromCallId: any(named: 'fromCallId'),
        toCallId: any(named: 'toCallId'),
      ),
    ).thenAnswer((_) async => true);
    when(() => callKit.endCall(callId: any(named: 'callId'), reason: any(named: 'reason')))
        .thenAnswer((_) async {});
    when(
      () => androidCall.startCallForegroundService(
        callId: any(named: 'callId'),
        hasVideo: any(named: 'hasVideo'),
        callerName: any(named: 'callerName'),
        isGroup: any(named: 'isGroup'),
      ),
    ).thenAnswer((_) async {});
    when(() => androidCall.stopCallForegroundService(callId: any(named: 'callId')))
        .thenAnswer((_) async {});
    when(
      () => gateway.sfuSendControl(
        roomId: any(named: 'roomId'),
        action: any(named: 'action'),
        params: any(named: 'params'),
      ),
    ).thenAnswer((_) async => '{}');
    when(
      () => gateway.sfuUpdateViewport(
        roomId: any(named: 'roomId'),
        visibleProducerIds: any(named: 'visibleProducerIds'),
        isAppMinimized: any(named: 'isAppMinimized'),
      ),
    ).thenAnswer((_) async {});
    when(() => gateway.leaveGroupCall(roomId: any(named: 'roomId'))).thenAnswer((_) async {});
  }

  ProviderContainer createContainer({bool? isWayland}) {
    const session = AuthSessionDto(
      user: UserProfileDto(id: 'u-local', username: 'local', displayName: 'Local User'),
      deviceId: 'dev-1',
    );
    return ProviderContainer(
      overrides: <Override>[
        sfuCallGatewayProvider.overrideWithValue(gateway),
        webRtcMediaBridgeProvider.overrideWithValue(webRtc),
        callKitBridgeProvider.overrideWithValue(callKit),
        androidCallBridgeProvider.overrideWithValue(androidCall),
        screenShareBridgeProvider.overrideWithValue(screenShareBridge),
        chatCoreSdkProvider.overrideWithValue(coreSdk),
        initialAuthSessionProvider.overrideWithValue(session),
        if (isWayland != null) screenShareWaylandOverrideProvider.overrideWithValue(isWayland),
      ],
    );
  }

  Future<void> dispose() async {
    await sfuEvents.close();
    await coreEvents.close();
    await shareEvents.close();
  }
}
