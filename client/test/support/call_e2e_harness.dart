import 'dart:async';

import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:mocktail/mocktail.dart';

class MockChatCoreSdk extends Mock implements ChatCoreSdk {}

class MockChatCallSdk extends Mock implements ChatCallSdk {}

class MockCallKitBridge extends Mock implements CallKitBridge {}

class MockAndroidCallBridge extends Mock implements AndroidCallBridge {}

class MockDesktopNotificationBridge extends Mock implements DesktopNotificationBridge {}

class MockWebRtcMediaBridge extends Mock implements WebRtcMediaBridge {}

void registerCallFallbackValues() {
  registerFallbackValue(CallMediaKindDto.audio);
  registerFallbackValue(PageDirection.before);
  registerFallbackValue(
    const CallMediaStateDto(
      micMuted: false,
      cameraEnabled: false,
      screenShareActive: false,
      audioFirstFallbackActive: false,
    ),
  );
  registerFallbackValue(const AbuseReportInputDto(reasonCode: 'SPAM'));
}

/// Reusable test harness bundling call SDK, WebRTC, and 5-OS bridge mocks plus broadcast streams.
class CallTestHarness {
  CallTestHarness({bool stubDefaults = true})
      : coreSdk = MockChatCoreSdk(),
        callSdk = MockChatCallSdk(),
        callKit = MockCallKitBridge(),
        androidCall = MockAndroidCallBridge(),
        desktopNotify = MockDesktopNotificationBridge(),
        webRtc = MockWebRtcMediaBridge(),
        coreEvents = StreamController<CoreEvent>.broadcast(),
        callEvents = StreamController<CallSignalEventDto>.broadcast(),
        callKitActions = StreamController<CallKitActionEvent>.broadcast(),
        androidEvents = StreamController<AndroidCallEvent>.broadcast(),
        desktopEvents = StreamController<DesktopNotificationEvent>.broadcast() {
    if (stubDefaults) {
      stubBaseStreams();
      stubDefaultBridgeActions();
    }
  }

  final MockChatCoreSdk coreSdk;
  final MockChatCallSdk callSdk;
  final MockCallKitBridge callKit;
  final MockAndroidCallBridge androidCall;
  final MockDesktopNotificationBridge desktopNotify;
  final MockWebRtcMediaBridge webRtc;
  final StreamController<CoreEvent> coreEvents;
  final StreamController<CallSignalEventDto> callEvents;
  final StreamController<CallKitActionEvent> callKitActions;
  final StreamController<AndroidCallEvent> androidEvents;
  final StreamController<DesktopNotificationEvent> desktopEvents;

  void stubBaseStreams() {
    when(() => coreSdk.events).thenAnswer((_) => coreEvents.stream);
    when(callSdk.watchCallEvents).thenAnswer((_) => callEvents.stream);
    when(
      () => callSdk.updatePushTokens(
        pushToken: any(named: 'pushToken'),
        voipPushToken: any(named: 'voipPushToken'),
      ),
    ).thenAnswer((_) async {});
    when(() => callKit.actions).thenAnswer((_) => callKitActions.stream);
    when(callKit.getVoipPushToken).thenAnswer((_) async => null);
    when(() => androidCall.events).thenAnswer((_) => androidEvents.stream);
    when(() => desktopNotify.events).thenAnswer((_) => desktopEvents.stream);
  }

  void stubDefaultBridgeActions() {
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
        callerName: any(named: 'callerName'),
        isGroup: any(named: 'isGroup'),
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
    when(
      () => webRtc.createIceRestartAnswer(
        callId: any(named: 'callId'),
        remoteSdpOffer: any(named: 'remoteSdpOffer'),
      ),
    ).thenAnswer((_) async => 'v=0-ice-restart-answer');
    when(() => webRtc.disposeSession(callId: any(named: 'callId'))).thenAnswer((_) async {});
  }

  ProviderContainer createContainer({
    bool includeCoreSdk = false,
    AuthSessionDto? initialSession,
    List<Override> extraOverrides = const <Override>[],
  }) {
    return ProviderContainer(
      overrides: <Override>[
        if (includeCoreSdk) chatCoreSdkProvider.overrideWithValue(coreSdk),
        chatCallSdkProvider.overrideWithValue(callSdk),
        callKitBridgeProvider.overrideWithValue(callKit),
        androidCallBridgeProvider.overrideWithValue(androidCall),
        desktopNotificationBridgeProvider.overrideWithValue(desktopNotify),
        webRtcMediaBridgeProvider.overrideWithValue(webRtc),
        if (initialSession != null) initialAuthSessionProvider.overrideWithValue(initialSession),
        ...extraOverrides,
      ],
    );
  }

  Future<void> dispose() async {
    await coreEvents.close();
    await callEvents.close();
    await callKitActions.close();
    await androidEvents.close();
    await desktopEvents.close();
  }
}
