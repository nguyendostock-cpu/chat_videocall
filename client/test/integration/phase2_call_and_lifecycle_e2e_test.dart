import 'dart:async';

import 'package:chat_client/app/app.dart';
import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/pages/call/call_page.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/pages/chat/conversation_list_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/widgets/platform/permission_health_wizard_card.dart';
import 'package:chat_client/widgets/safety/delete_account_dialog.dart';
import 'package:chat_client/widgets/safety/report_abuse_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

class _MockChatCallSdk extends Mock implements ChatCallSdk {}

class _MockCallKitBridge extends Mock implements CallKitBridge {}

class _MockAndroidCallBridge extends Mock implements AndroidCallBridge {}

class _MockDesktopNotificationBridge extends Mock implements DesktopNotificationBridge {}

class _MockWebRtcMediaBridge extends Mock implements WebRtcMediaBridge {}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() {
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
  });

  group('Phase 2 E2E: 1-1 P2P Call (Invite -> Answer -> Audio-First -> ICE Restart -> Hangup)', () {
    testWidgets(
      'should execute full 1-1 video call lifecycle with Texture rendering and banners',
      (tester) async {
        // Arrange
        final callSdk = _MockChatCallSdk();
        final callKit = _MockCallKitBridge();
        final androidCall = _MockAndroidCallBridge();
        final desktopNotify = _MockDesktopNotificationBridge();
        final webRtc = _MockWebRtcMediaBridge();
        final callEvents = StreamController<CallSignalEventDto>.broadcast();
        final callKitActions = StreamController<CallKitActionEvent>.broadcast();
        final androidEvents = StreamController<AndroidCallEvent>.broadcast();
        final desktopEvents = StreamController<DesktopNotificationEvent>.broadcast();
        addTearDown(() async {
          await callEvents.close();
          await callKitActions.close();
          await androidEvents.close();
          await desktopEvents.close();
        });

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
        when(callSdk.getIceServers).thenAnswer(
          (_) async => const IceServersConfigDto(
            ttlSecs: 43200,
            iceServers: <IceServerDto>[
              IceServerDto(urls: <String>['stun:turn.example:3478']),
              IceServerDto(
                urls: <String>['turns:turn.example:443?transport=tcp'],
                username: '1700000:u-alice',
                credential: 'ephemeral-hmac',
              ),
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
            sdp: 'v=0-offer-e2e',
            localTextureId: 101,
            remoteTextureId: 202,
          ),
        );
        when(
          () => webRtc.rebindSession(
            fromCallId: any(named: 'fromCallId'),
            toCallId: 'call-e2e-1',
          ),
        ).thenAnswer((_) async => true);
        when(
          () => callSdk.callStart1to1(
            conversationId: 'conv-e2e-call',
            mediaKind: CallMediaKindDto.video,
            sdpOffer: 'v=0-offer-e2e',
          ),
        ).thenAnswer((_) async => 'call-e2e-1');
        when(
          () => callKit.reportOutgoingCall(
            callId: 'call-e2e-1',
            calleeName: 'Bob Nguyễn',
            hasVideo: true,
          ),
        ).thenAnswer((_) async {});
        when(
          () => callKit.setMuted(
            callId: 'call-e2e-1',
            muted: any(named: 'muted'),
          ),
        ).thenAnswer((_) async {});
        when(
          () => androidCall.registerTelecomConnection(
            callId: 'call-e2e-1',
            callerName: 'Bob Nguyễn',
            isOutgoing: true,
          ),
        ).thenAnswer((_) async => true);
        when(
          () => androidCall.startCallForegroundService(
            callId: 'call-e2e-1',
            hasVideo: true,
          ),
        ).thenAnswer((_) async {});
        when(
          () => webRtc.setRemoteDescription(
            callId: 'call-e2e-1',
            sdp: any(named: 'sdp'),
            isOffer: any(named: 'isOffer'),
          ),
        ).thenAnswer((_) async {});
        when(() => callKit.reportCallConnected(callId: 'call-e2e-1')).thenAnswer((_) async {});
        when(() => webRtc.createIceRestartOffer(callId: 'call-e2e-1'))
            .thenAnswer((_) async => 'v=0-restart-e2e');
        when(
          () => callSdk.callSendIceRestart(
            callId: 'call-e2e-1',
            sdp: 'v=0-restart-e2e',
            isAnswer: false,
          ),
        ).thenAnswer((_) async {});
        when(() => callSdk.callHangup(callId: 'call-e2e-1', reason: 'NORMAL'))
            .thenAnswer((_) async {});
        when(() => webRtc.disposeSession(callId: 'call-e2e-1')).thenAnswer((_) async {});
        when(() => callKit.endCall(callId: 'call-e2e-1', reason: any(named: 'reason')))
            .thenAnswer((_) async {});
        when(() => androidCall.dismissIncomingCallNotification(callId: 'call-e2e-1'))
            .thenAnswer((_) async => true);
        when(
          () => androidCall.endTelecomConnection(
            callId: 'call-e2e-1',
            reason: any(named: 'reason'),
          ),
        ).thenAnswer((_) async => true);
        when(() => androidCall.stopCallForegroundService(callId: 'call-e2e-1'))
            .thenAnswer((_) async {});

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

        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: const MaterialApp(home: CallPage(callId: 'call-e2e-1')),
          ),
        );

        // Act 1: Invite
        final callNotifier = container.read(callControllerProvider.notifier);
        final startedId = await callNotifier.startOutgoingCall(
          conversationId: 'conv-e2e-call',
          peerUserId: 'u-bob',
          peerDisplayName: 'Bob Nguyễn',
          mediaKind: CallMediaKind.video,
        );
        await tester.pumpAndSettle();

        expect(startedId, 'call-e2e-1');
        expect(find.byType(Texture), findsNWidgets(2));
        verify(
          () => webRtc.rebindSession(
            fromCallId: any(named: 'fromCallId'),
            toCallId: 'call-e2e-1',
          ),
        ).called(1);
        verify(
          () => androidCall.registerTelecomConnection(
            callId: 'call-e2e-1',
            callerName: 'Bob Nguyễn',
            isOutgoing: true,
          ),
        ).called(1);

        // Act 2: Remote Answer directly activates call & cancels CallKit watchdog (no fake CONNECTED)
        callEvents.add(
          const CallSignalEventDto(
            callId: 'call-e2e-1',
            eventType: 'ANSWER',
            payloadJson: '{"sdp_answer":"v=0-answer-e2e"}',
          ),
        );
        await tester.pumpAndSettle();
        expect(container.read(callControllerProvider).phase, CallUiPhase.active);
        expect(container.read(callControllerProvider).connectedAtMs, isNotNull);
        verify(() => callKit.reportCallConnected(callId: 'call-e2e-1')).called(1);

        // Act 3: Audio-First Fallback -> shows banner and pauses Texture rendering
        callEvents.add(
          const CallSignalEventDto(
            callId: 'call-e2e-1',
            eventType: 'AUDIO_FIRST_FALLBACK',
            payloadJson: '{"audio_first_fallback_active":true}',
          ),
        );
        await tester.pumpAndSettle();
        expect(find.text(L10nKeys.resolve(L10nKeys.callAudioFirstBanner)), findsOneWidget);
        expect(find.byType(Texture), findsNothing);

        // Act 4: ICE Restart on Wi-Fi <-> Cellular handover
        await container.read(callControllerProvider.notifier).triggerIceRestart();
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));
        expect(find.text(L10nKeys.resolve(L10nKeys.callReconnectingBanner)), findsWidgets);
        verify(
          () => callSdk.callSendIceRestart(
            callId: 'call-e2e-1',
            sdp: 'v=0-restart-e2e',
            isAnswer: false,
          ),
        ).called(1);

        // Act 5: Hangup via UI button -> ends call and disposes WebRTC + CallKit + Telecom + FGS
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionHangup)));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));

        expect(container.read(callControllerProvider).phase, CallUiPhase.ended);
        verify(() => callSdk.callHangup(callId: 'call-e2e-1', reason: 'NORMAL')).called(1);
        verify(() => webRtc.disposeSession(callId: 'call-e2e-1')).called(1);
        verify(() => androidCall.dismissIncomingCallNotification(callId: 'call-e2e-1')).called(1);
        verify(() => androidCall.endTelecomConnection(callId: 'call-e2e-1', reason: 'NORMAL'))
            .called(1);
        verify(() => androidCall.stopCallForegroundService(callId: 'call-e2e-1')).called(1);
      },
    );

    testWidgets(
      'should auto-mount CallController at ChatClientApp root, sync VoIP token, auto-push CallPage, '
      'activate on accept without MEDIA_CONNECTED, ignore local ANSWERED_ELSEWHERE, deduplicate WS '
      'SDP replay, and open ChatRoomPage with peer title on notification click',
      (tester) async {
        // Arrange
        final coreSdk = _MockChatCoreSdk();
        final callSdk = _MockChatCallSdk();
        final callKit = _MockCallKitBridge();
        final androidCall = _MockAndroidCallBridge();
        final desktopNotify = _MockDesktopNotificationBridge();
        final webRtc = _MockWebRtcMediaBridge();
        final coreEvents = StreamController<CoreEvent>.broadcast();
        final callEvents = StreamController<CallSignalEventDto>.broadcast();
        final callKitActions = StreamController<CallKitActionEvent>.broadcast();
        final androidEvents = StreamController<AndroidCallEvent>.broadcast();
        final desktopEvents = StreamController<DesktopNotificationEvent>.broadcast();
        addTearDown(() async {
          await coreEvents.close();
          await callEvents.close();
          await callKitActions.close();
          await androidEvents.close();
          await desktopEvents.close();
        });

        when(() => coreSdk.events).thenAnswer((_) => coreEvents.stream);
        when(() => coreSdk.listConversations(limit: 50)).thenAnswer(
          (_) async => const <ConversationSummaryDto>[
            ConversationSummaryDto(
              id: 'conv-minh',
              isGroup: false,
              title: 'Minh Châu',
              unreadCount: 1,
              lastMessagePreview: 'Alo nghe máy nhé',
              lastMessageAtMs: 1700009000,
            ),
          ],
        );
        when(
          () => coreSdk.getMessagesPage(
            conversationId: 'conv-minh',
            direction: any(named: 'direction'),
            limit: any(named: 'limit'),
            anchorRowId: any(named: 'anchorRowId'),
          ),
        ).thenAnswer((_) async => const <MessageDto>[]);
        when(
          () => coreSdk.markConversationRead(
            conversationId: any(named: 'conversationId'),
            seqId: any(named: 'seqId'),
          ),
        ).thenAnswer((_) async {});

        when(callSdk.watchCallEvents).thenAnswer((_) => callEvents.stream);
        when(
          () => callSdk.updatePushTokens(
            pushToken: any(named: 'pushToken'),
            voipPushToken: any(named: 'voipPushToken'),
          ),
        ).thenAnswer((_) async {});
        when(callSdk.getIceServers).thenAnswer(
          (_) async => const IceServersConfigDto(ttlSecs: 43200, iceServers: <IceServerDto>[]),
        );
        when(
          () => callSdk.handleIncomingCallPush(
            callId: any(named: 'callId'),
            conversationId: any(named: 'conversationId'),
            callerUserId: any(named: 'callerUserId'),
            callerDisplayName: any(named: 'callerDisplayName'),
            mediaKind: any(named: 'mediaKind'),
            createdAtMs: any(named: 'createdAtMs'),
            sdpOffer: any(named: 'sdpOffer'),
          ),
        ).thenAnswer((_) async {});
        when(
          () => webRtc.createAnswer(
            callId: 'call-root-1',
            remoteSdpOffer: 'v=0-offer-root',
            videoEnabled: true,
            iceServers: any(named: 'iceServers'),
          ),
        ).thenAnswer(
          (_) async => const WebRtcSessionResult(
            sdp: 'v=0-answer-root',
            localTextureId: 31,
            remoteTextureId: 32,
          ),
        );
        when(() => callSdk.callAnswer(callId: 'call-root-1', sdpAnswer: 'v=0-answer-root'))
            .thenAnswer((_) async {});
        when(() => callSdk.callHangup(callId: 'call-root-1', reason: 'NORMAL'))
            .thenAnswer((_) async {});
        when(
          () => webRtc.createOffer(
            callId: any(named: 'callId'),
            videoEnabled: false,
            iceServers: any(named: 'iceServers'),
          ),
        ).thenAnswer((_) async => const WebRtcSessionResult(sdp: 'v=0-out-offer'));
        when(
          () => webRtc.rebindSession(
            fromCallId: any(named: 'fromCallId'),
            toCallId: 'call-out-minh',
          ),
        ).thenAnswer((_) async => true);
        when(
          () => callSdk.callStart1to1(
            conversationId: 'conv-minh',
            mediaKind: CallMediaKindDto.audio,
            sdpOffer: 'v=0-out-offer',
          ),
        ).thenAnswer((_) async => 'call-out-minh');
        when(() => webRtc.disposeSession(callId: any(named: 'callId'))).thenAnswer((_) async {});

        when(() => callKit.actions).thenAnswer((_) => callKitActions.stream);
        when(callKit.getVoipPushToken).thenAnswer((_) async => 'cached-voip-root-99');
        when(
          () => callKit.reportIncomingCall(
            callId: any(named: 'callId'),
            callerName: any(named: 'callerName'),
            hasVideo: any(named: 'hasVideo'),
          ),
        ).thenAnswer((_) async {});
        when(
          () => callKit.reportOutgoingCall(
            callId: any(named: 'callId'),
            calleeName: any(named: 'calleeName'),
            hasVideo: any(named: 'hasVideo'),
          ),
        ).thenAnswer((_) async {});
        when(() => callKit.reportCallConnected(callId: any(named: 'callId')))
            .thenAnswer((_) async {});
        when(() => callKit.endCall(callId: any(named: 'callId'), reason: any(named: 'reason')))
            .thenAnswer((_) async {});

        when(() => androidCall.events).thenAnswer((_) => androidEvents.stream);
        when(
          () => androidCall.registerTelecomConnection(
            callId: any(named: 'callId'),
            callerName: any(named: 'callerName'),
            isOutgoing: any(named: 'isOutgoing'),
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
          () => androidCall.startCallForegroundService(
            callId: any(named: 'callId'),
            hasVideo: any(named: 'hasVideo'),
          ),
        ).thenAnswer((_) async {});
        when(() => androidCall.stopCallForegroundService(callId: any(named: 'callId')))
            .thenAnswer((_) async {});
        when(
          () => androidCall.endTelecomConnection(
            callId: any(named: 'callId'),
            reason: any(named: 'reason'),
          ),
        ).thenAnswer((_) async => true);

        when(() => desktopNotify.events).thenAnswer((_) => desktopEvents.stream);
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

        const initialSession = AuthSessionDto(
          user: UserProfileDto(id: 'u-bob', username: 'bob', displayName: 'Bob'),
          deviceId: 'dev-callee-win',
        );

        final container = ProviderContainer(
          overrides: [
            chatCoreSdkProvider.overrideWithValue(coreSdk),
            chatCallSdkProvider.overrideWithValue(callSdk),
            callKitBridgeProvider.overrideWithValue(callKit),
            androidCallBridgeProvider.overrideWithValue(androidCall),
            desktopNotificationBridgeProvider.overrideWithValue(desktopNotify),
            webRtcMediaBridgeProvider.overrideWithValue(webRtc),
            initialAuthSessionProvider.overrideWithValue(initialSession),
          ],
        );
        addTearDown(container.dispose);

        // Act 1: Mount ChatClientApp directly (NO manual callControllerProvider read!)
        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: const ChatClientApp(),
          ),
        );
        await tester.pumpAndSettle();

        // Assert: landed on ConversationListPage & cached VoIP token synced automatically
        expect(find.byType(ConversationListPage), findsOneWidget);
        verify(callKit.getVoipPushToken).called(1);
        verify(() => callSdk.updatePushTokens(voipPushToken: 'cached-voip-root-99')).called(1);

        // Act 2: Push-wake followed by WS INCOMING_INVITE replay -> no double ring, auto-push CallPage
        callKitActions.add(
          const CallKitActionEvent(
            kind: CallKitActionKind.incomingPush,
            callId: 'call-root-1',
            conversationId: 'conv-minh',
            callerUserId: 'u-minh',
            callerName: 'Minh Châu',
            hasVideo: true,
            createdAtMs: 1700009100,
          ),
        );
        await tester.pumpAndSettle();
        expect(find.byType(CallPage), findsOneWidget);

        callEvents.add(
          const CallSignalEventDto(
            callId: 'call-root-1',
            eventType: 'INCOMING_INVITE',
            payloadJson: '{"conversation_id":"conv-minh","caller_user_id":"u-minh",'
                '"caller_display_name":"Minh Châu","media_kind":"VIDEO",'
                '"sdp_offer":"v=0-offer-root"}',
          ),
        );
        await tester.pumpAndSettle();
        verifyNever(
          () => callKit.reportIncomingCall(
            callId: 'call-root-1',
            callerName: any(named: 'callerName'),
            hasVideo: any(named: 'hasVideo'),
          ),
        );
        verify(
          () => desktopNotify.notifyIncomingCall(
            callId: 'call-root-1',
            conversationId: 'conv-minh',
            callerName: 'Minh Châu',
            hasVideo: true,
            activeConversationId: any(named: 'activeConversationId'),
            isAppForeground: any(named: 'isAppForeground'),
            isDndEnabled: any(named: 'isDndEnabled'),
          ),
        ).called(1);

        // Act 3: Tap Accept Video -> Active + CallKit reportCallConnected (NO fake MEDIA_CONNECTED)
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionAcceptVideo)));
        await tester.pumpAndSettle();
        expect(container.read(callControllerProvider).phase, CallUiPhase.active);
        verify(() => callKit.reportCallConnected(callId: 'call-root-1')).called(1);

        // Act 4: ANSWERED_ELSEWHERE echoing local deviceId -> ignored safely (BLK-G3-P2-01)
        callEvents.add(
          const CallSignalEventDto(
            callId: 'call-root-1',
            eventType: 'ANSWERED_ELSEWHERE',
            payloadJson: '{"winning_device_id":"dev-callee-win"}',
          ),
        );
        await tester.pumpAndSettle();
        expect(container.read(callControllerProvider).phase, CallUiPhase.active);
        verifyNever(
          () => callKit.endCall(callId: any(named: 'callId'), reason: any(named: 'reason')),
        );

        // Hangup & return to home
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionHangup)));
        await tester.pumpAndSettle();
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionClose)));
        await tester.pumpAndSettle();
        expect(find.byType(ConversationListPage), findsOneWidget);

        // Act 5: Desktop notification click navigates to ChatRoomPage displaying peer title (MED-G3-P2-01)
        desktopEvents.add(
          const DesktopNotificationEvent(
            kind: DesktopNotificationEventKind.notificationClicked,
            notificationId: 'notif-minh',
            conversationId: 'conv-minh',
          ),
        );
        await tester.pumpAndSettle();
        expect(find.byType(ChatRoomPage), findsOneWidget);
        expect(find.text('Minh Châu'), findsOneWidget);

        // Act 6: Starting call from ChatRoomPage passes real conversation title 'Minh Châu'
        await tester.tap(find.byIcon(Icons.call));
        await tester.pumpAndSettle();
        expect(find.byType(CallPage), findsOneWidget);
        expect(container.read(callControllerProvider).peerDisplayName, 'Minh Châu');
        verify(
          () => callKit.reportOutgoingCall(
            callId: 'call-out-minh',
            calleeName: 'Minh Châu',
            hasVideo: false,
          ),
        ).called(1);
      },
    );

    testWidgets(
      'should auto-navigate to CallPage from ConversationListPage when watchCallEvents emits '
      'INCOMING_INVITE directly',
      (tester) async {
        // Arrange
        final coreSdk = _MockChatCoreSdk();
        final callSdk = _MockChatCallSdk();
        final callKit = _MockCallKitBridge();
        final androidCall = _MockAndroidCallBridge();
        final desktopNotify = _MockDesktopNotificationBridge();
        final webRtc = _MockWebRtcMediaBridge();
        final coreEvents = StreamController<CoreEvent>.broadcast();
        final callEvents = StreamController<CallSignalEventDto>.broadcast();
        final callKitActions = StreamController<CallKitActionEvent>.broadcast();
        final androidEvents = StreamController<AndroidCallEvent>.broadcast();
        final desktopEvents = StreamController<DesktopNotificationEvent>.broadcast();
        addTearDown(() async {
          await coreEvents.close();
          await callEvents.close();
          await callKitActions.close();
          await androidEvents.close();
          await desktopEvents.close();
        });

        when(() => coreSdk.events).thenAnswer((_) => coreEvents.stream);
        when(() => coreSdk.listConversations(limit: 50))
            .thenAnswer((_) async => const <ConversationSummaryDto>[]);
        when(callSdk.watchCallEvents).thenAnswer((_) => callEvents.stream);
        when(callSdk.getIceServers).thenAnswer(
          (_) async => const IceServersConfigDto(ttlSecs: 43200, iceServers: <IceServerDto>[]),
        );
        when(
          () => webRtc.createAnswer(
            callId: 'call-ws-direct-1',
            remoteSdpOffer: 'v=0-ws-direct-offer',
            videoEnabled: false,
            iceServers: any(named: 'iceServers'),
          ),
        ).thenAnswer((_) async => const WebRtcSessionResult(sdp: 'v=0-ws-direct-answer'));
        when(
          () => callSdk.callAnswer(
            callId: 'call-ws-direct-1',
            sdpAnswer: 'v=0-ws-direct-answer',
          ),
        ).thenAnswer((_) async {});
        when(() => callKit.actions).thenAnswer((_) => callKitActions.stream);
        when(callKit.getVoipPushToken).thenAnswer((_) async => null);
        when(
          () => callKit.reportIncomingCall(
            callId: any(named: 'callId'),
            callerName: any(named: 'callerName'),
            hasVideo: any(named: 'hasVideo'),
          ),
        ).thenAnswer((_) async {});
        when(() => callKit.reportCallConnected(callId: 'call-ws-direct-1'))
            .thenAnswer((_) async {});
        when(() => androidCall.events).thenAnswer((_) => androidEvents.stream);
        when(
          () => androidCall.registerTelecomConnection(
            callId: any(named: 'callId'),
            callerName: any(named: 'callerName'),
            isOutgoing: any(named: 'isOutgoing'),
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
          () => androidCall.startCallForegroundService(
            callId: any(named: 'callId'),
            hasVideo: any(named: 'hasVideo'),
          ),
        ).thenAnswer((_) async {});
        when(() => desktopNotify.events).thenAnswer((_) => desktopEvents.stream);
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

        const initialSession = AuthSessionDto(
          user: UserProfileDto(id: 'u-bob', username: 'bob', displayName: 'Bob'),
          deviceId: 'dev-callee-ws',
        );
        final container = ProviderContainer(
          overrides: [
            chatCoreSdkProvider.overrideWithValue(coreSdk),
            chatCallSdkProvider.overrideWithValue(callSdk),
            callKitBridgeProvider.overrideWithValue(callKit),
            androidCallBridgeProvider.overrideWithValue(androidCall),
            desktopNotificationBridgeProvider.overrideWithValue(desktopNotify),
            webRtcMediaBridgeProvider.overrideWithValue(webRtc),
            initialAuthSessionProvider.overrideWithValue(initialSession),
          ],
        );
        addTearDown(container.dispose);

        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: const ChatClientApp(),
          ),
        );
        await tester.pumpAndSettle();
        expect(find.byType(ConversationListPage), findsOneWidget);

        // Act: inject INCOMING_INVITE directly on watchCallEvents() and accept
        callEvents.add(
          const CallSignalEventDto(
            callId: 'call-ws-direct-1',
            eventType: 'INCOMING_INVITE',
            payloadJson: '{"conversation_id":"conv-lan","caller_user_id":"u-lan",'
                '"caller_display_name":"Lan Anh","media_kind":"AUDIO",'
                '"sdp_offer":"v=0-ws-direct-offer"}',
          ),
        );
        await tester.pumpAndSettle();

        // Assert auto-pushed CallPage, then Accept transitions to Active + CallKit connected
        expect(find.byType(CallPage), findsOneWidget);
        expect(find.text('Lan Anh'), findsOneWidget);

        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionAcceptAudio)));
        await tester.pumpAndSettle();
        expect(container.read(callControllerProvider).phase, CallUiPhase.active);
        verify(() => callKit.reportCallConnected(callId: 'call-ws-direct-1')).called(1);
      },
    );
  });

  group('Phase 2 E2E: Store Safety (ReportAbuse + DeleteAccount)', () {
    testWidgets(
      'should report abuse, immediately block user, and enforce server-confirmed account deletion',
      (tester) async {
        // Arrange
        final coreSdk = _MockChatCoreSdk();
        final callSdk = _MockChatCallSdk();
        final events = StreamController<CoreEvent>.broadcast();
        addTearDown(events.close);
        when(() => coreSdk.events).thenAnswer((_) => events.stream);
        when(() => callSdk.reportAbuse(any())).thenAnswer((_) async => 'rep-e2e-42');
        when(() => coreSdk.blockUser('u-harasser')).thenAnswer((_) async {});
        when(() => callSdk.deleteAccount(currentPassword: 'bad-pw')).thenThrow(
          const CoreError(
            code: CoreErrorCode.forbidden,
            isRetryable: false,
            userHintKey: L10nKeys.errorForbidden,
          ),
        );
        when(() => callSdk.deleteAccount(currentPassword: 'correct-pw')).thenAnswer((_) async {});

        const initialSession = AuthSessionDto(
          user: UserProfileDto(id: 'u-me', username: 'alice', displayName: 'Alice'),
          deviceId: 'dev-1',
        );
        final container = ProviderContainer(
          overrides: [
            chatCoreSdkProvider.overrideWithValue(coreSdk),
            chatCallSdkProvider.overrideWithValue(callSdk),
            initialAuthSessionProvider.overrideWithValue(initialSession),
          ],
        );
        addTearDown(container.dispose);
        final sub = container.listen(sessionProvider, (_, __) {});
        addTearDown(sub.close);

        // Act 1: ReportAbuseDialog -> Submit -> Block User
        final safetyNotifier = container.read(safetyControllerProvider.notifier);
        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: MaterialApp(
              home: Scaffold(
                body: ReportAbuseDialog(
                  targetDisplayName: 'Harasser',
                  onSubmitReport: (reason, details) async {
                    final id = await safetyNotifier.submitReport(
                      reason: reason,
                      targetUserId: 'u-harasser',
                      details: details,
                    );
                    return id != null ? null : 'err';
                  },
                  onBlockUser: () => safetyNotifier.blockReportedUser('u-harasser'),
                ),
              ),
            ),
          ),
        );
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyReportSubmit)));
        await tester.pumpAndSettle();
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyReportBlockUser)));
        await tester.pumpAndSettle();

        verify(() => callSdk.reportAbuse(any())).called(1);
        verify(() => coreSdk.blockUser('u-harasser')).called(1);

        // Act 2: DeleteAccountDialog -> wrong password preserves session -> right password clears
        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: MaterialApp(
              home: Scaffold(
                body: DeleteAccountDialog(
                  onConfirmDelete: (password) async {
                    final ok = await safetyNotifier.deleteAccount(password);
                    return ok ? null : container.read(safetyControllerProvider).errorMessage;
                  },
                ),
              ),
            ),
          ),
        );
        await tester.enterText(find.byType(TextField), 'bad-pw');
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyDeleteConfirm)));
        await tester.pumpAndSettle();
        expect(container.read(authSessionProvider), isNotNull);

        await tester.enterText(find.byType(TextField), 'correct-pw');
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyDeleteConfirm)));
        await tester.pumpAndSettle();
        expect(container.read(authSessionProvider), isNull);
      },
    );
  });

  group('Phase 2 E2E: PermissionHealthWizardCard, platform_storage & Desktop Notifications', () {
    final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;

    testWidgets(
      'should wire Android 14+ PermissionHealthWizardCard, filesDir MethodChannel & Desktop notify',
      (tester) async {
        // Arrange platform channels
        const storageChannel = MethodChannel('chat.videocall/platform_storage');
        const androidChannel = MethodChannel('chat.videocall/android_call');
        const desktopChannel = MethodChannel('chat.videocall/desktop_notify');
        final androidInvoked = <String>[];
        final desktopInvoked = <String>[];

        messenger.setMockMethodCallHandler(storageChannel, (call) async {
          if (call.method == 'getAppFilesDir') {
            return '/data/user/0/com.example.chat/files';
          }
          return null;
        });
        messenger.setMockMethodCallHandler(androidChannel, (call) async {
          androidInvoked.add(call.method);
          return switch (call.method) {
            'hasNotificationPermission' => true,
            'canUseFullScreenIntent' => false,
            'isIgnoringBatteryOptimizations' => false,
            _ => null,
          };
        });
        messenger.setMockMethodCallHandler(desktopChannel, (call) async {
          desktopInvoked.add(call.method);
          return null;
        });
        addTearDown(() {
          messenger.setMockMethodCallHandler(storageChannel, null);
          messenger.setMockMethodCallHandler(androidChannel, null);
          messenger.setMockMethodCallHandler(desktopChannel, null);
        });

        // Act 1: Resolve Android private filesDir (LOW-G3-R2-01)
        final paths = await resolveAppStoragePaths(
          platformOverride: ClientPlatform.android,
          ensureDirectoriesExist: false,
        );
        expect(paths.dbDirPath, '/data/user/0/com.example.chat/files/chat_videocall/db');

        // Act 2: Query Android 14+ permission health & drive PermissionHealthWizardCard
        final androidBridge = AndroidCallBridge(isAndroidOverride: true);
        addTearDown(androidBridge.dispose);
        final health = await androidBridge.checkPermissionHealth();
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PermissionHealthWizardCard(
                health: health,
                onOpenNotificationSettings: () {
                  unawaited(androidBridge.openNotificationSettings());
                },
                onOpenFullScreenIntentSettings: () {
                  unawaited(androidBridge.openFullScreenIntentSettings());
                },
                onOpenBatterySettings: () {
                  unawaited(androidBridge.openBatterySettings());
                },
                onRefresh: () {},
              ),
            ),
          ),
        );
        final openBtns = find.text(L10nKeys.resolve(L10nKeys.permissionWizardOpenSettings));
        expect(openBtns, findsNWidgets(2));
        await tester.tap(openBtns.at(0));
        await tester.tap(openBtns.at(1));
        await tester.pumpAndSettle();
        expect(
          androidInvoked,
          containsAll(<String>[
            'hasNotificationPermission',
            'openFullScreenIntentSettings',
            'openBatterySettings',
          ]),
        );

        // Act 3: Desktop incoming call notification respects DND & fires when allowed
        final desktopBridge = DesktopNotificationBridge();
        addTearDown(desktopBridge.dispose);
        final suppressed = await desktopBridge.notifyIncomingCall(
          callId: 'call-desk-1',
          conversationId: 'conv-1',
          callerName: 'Alice',
          hasVideo: true,
          activeConversationId: 'conv-1',
          isAppForeground: true,
          isDndEnabled: true,
        );
        final shown = await desktopBridge.notifyIncomingCall(
          callId: 'call-desk-2',
          conversationId: 'conv-2',
          callerName: 'Alice',
          hasVideo: false,
          activeConversationId: 'conv-1',
          isAppForeground: true,
          isDndEnabled: false,
        );
        expect(suppressed, isFalse);
        expect(shown, isTrue);
        expect(desktopInvoked, <String>['showIncomingCallNotification']);
      },
    );
  });
}
