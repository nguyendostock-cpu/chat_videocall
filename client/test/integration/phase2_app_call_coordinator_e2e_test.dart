import 'package:chat_client/app/app.dart';
import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/pages/call/call_page.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/pages/chat/conversation_list_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/callkit_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../support/call_e2e_harness.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(registerCallFallbackValues);

  group('Phase 2 E2E: AppCallCoordinator root mounting, push-wake & WS direct invite', () {
    testWidgets(
      'should auto-mount CallController at ChatClientApp root, sync VoIP token, auto-push CallPage, '
      'activate on accept without MEDIA_CONNECTED, ignore local ANSWERED_ELSEWHERE, deduplicate WS '
      'SDP replay, and open ChatRoomPage with peer title on notification click',
      (tester) async {
        // Arrange
        final harness = CallTestHarness();
        addTearDown(harness.dispose);

        when(() => harness.coreSdk.listConversations(limit: 50)).thenAnswer(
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
          () => harness.coreSdk.getMessagesPage(
            conversationId: 'conv-minh',
            direction: any(named: 'direction'),
            limit: any(named: 'limit'),
            anchorRowId: any(named: 'anchorRowId'),
          ),
        ).thenAnswer((_) async => const <MessageDto>[]);
        when(
          () => harness.coreSdk.markConversationRead(
            conversationId: any(named: 'conversationId'),
            seqId: any(named: 'seqId'),
          ),
        ).thenAnswer((_) async {});
        when(harness.callSdk.getIceServers).thenAnswer(
          (_) async => const IceServersConfigDto(ttlSecs: 43200, iceServers: <IceServerDto>[]),
        );
        when(
          () => harness.callSdk.handleIncomingCallPush(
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
          () => harness.webRtc.createAnswer(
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
        when(() => harness.callSdk.callAnswer(callId: 'call-root-1', sdpAnswer: 'v=0-answer-root'))
            .thenAnswer((_) async {});
        when(() => harness.callSdk.callHangup(callId: 'call-root-1', reason: 'NORMAL'))
            .thenAnswer((_) async {});
        when(
          () => harness.webRtc.createOffer(
            callId: any(named: 'callId'),
            videoEnabled: false,
            iceServers: any(named: 'iceServers'),
          ),
        ).thenAnswer((_) async => const WebRtcSessionResult(sdp: 'v=0-out-offer'));
        when(
          () => harness.callSdk.callStart1to1(
            conversationId: 'conv-minh',
            mediaKind: CallMediaKindDto.audio,
            sdpOffer: 'v=0-out-offer',
          ),
        ).thenAnswer((_) async => 'call-out-minh');
        when(harness.callKit.getVoipPushToken).thenAnswer((_) async => 'cached-voip-root-99');

        const initialSession = AuthSessionDto(
          user: UserProfileDto(id: 'u-bob', username: 'bob', displayName: 'Bob'),
          deviceId: 'dev-callee-win',
        );
        final container = harness.createContainer(
          includeCoreSdk: true,
          initialSession: initialSession,
        );
        addTearDown(container.dispose);

        // Act 1: Mount ChatClientApp directly
        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: const ChatClientApp(),
          ),
        );
        await tester.pumpAndSettle();

        // Assert 1
        expect(find.byType(ConversationListPage), findsOneWidget);
        verify(harness.callKit.getVoipPushToken).called(1);
        verify(() => harness.callSdk.updatePushTokens(voipPushToken: 'cached-voip-root-99'))
            .called(1);

        // Act 2: Push-wake followed by WS INCOMING_INVITE replay -> no double ring, auto-push CallPage
        harness.callKitActions.add(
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

        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-root-1',
            eventType: 'INCOMING_INVITE',
            payloadJson: '{"conversation_id":"conv-minh","caller_user_id":"u-minh",'
                '"caller_display_name":"Minh Châu","media_kind":"VIDEO",'
                '"sdp_offer":"v=0-offer-root"}',
          ),
        );
        await tester.pumpAndSettle();

        // Assert 2
        verifyNever(
          () => harness.callKit.reportIncomingCall(
            callId: 'call-root-1',
            callerName: any(named: 'callerName'),
            hasVideo: any(named: 'hasVideo'),
          ),
        );
        verify(
          () => harness.desktopNotify.notifyIncomingCall(
            callId: 'call-root-1',
            conversationId: 'conv-minh',
            callerName: 'Minh Châu',
            hasVideo: true,
            activeConversationId: any(named: 'activeConversationId'),
            isAppForeground: any(named: 'isAppForeground'),
            isDndEnabled: any(named: 'isDndEnabled'),
          ),
        ).called(1);

        // Act 3: Tap Accept Video -> Active + CallKit reportCallConnected
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionAcceptVideo)));
        await tester.pumpAndSettle();
        expect(container.read(callControllerProvider).phase, CallUiPhase.active);
        verify(() => harness.callKit.reportCallConnected(callId: 'call-root-1')).called(1);

        // Act 4: ANSWERED_ELSEWHERE echoing local deviceId -> ignored safely
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-root-1',
            eventType: 'ANSWERED_ELSEWHERE',
            payloadJson: '{"winning_device_id":"dev-callee-win"}',
          ),
        );
        await tester.pumpAndSettle();
        expect(container.read(callControllerProvider).phase, CallUiPhase.active);
        verifyNever(
          () => harness.callKit.endCall(callId: any(named: 'callId'), reason: any(named: 'reason')),
        );

        // Hangup & return to home
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionHangup)));
        await tester.pumpAndSettle();
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionClose)));
        await tester.pumpAndSettle();
        expect(find.byType(ConversationListPage), findsOneWidget);

        // Act 5: Desktop notification click navigates to ChatRoomPage displaying peer title
        harness.desktopEvents.add(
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

        // Assert 6
        expect(find.byType(CallPage), findsOneWidget);
        expect(container.read(callControllerProvider).peerDisplayName, 'Minh Châu');
        verify(
          () => harness.callKit.reportOutgoingCall(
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
        final harness = CallTestHarness();
        addTearDown(harness.dispose);

        when(() => harness.coreSdk.listConversations(limit: 50))
            .thenAnswer((_) async => const <ConversationSummaryDto>[]);
        when(harness.callSdk.getIceServers).thenAnswer(
          (_) async => const IceServersConfigDto(ttlSecs: 43200, iceServers: <IceServerDto>[]),
        );
        when(
          () => harness.webRtc.createAnswer(
            callId: 'call-ws-direct-1',
            remoteSdpOffer: 'v=0-ws-direct-offer',
            videoEnabled: false,
            iceServers: any(named: 'iceServers'),
          ),
        ).thenAnswer((_) async => const WebRtcSessionResult(sdp: 'v=0-ws-direct-answer'));
        when(
          () => harness.callSdk.callAnswer(
            callId: 'call-ws-direct-1',
            sdpAnswer: 'v=0-ws-direct-answer',
          ),
        ).thenAnswer((_) async {});

        const initialSession = AuthSessionDto(
          user: UserProfileDto(id: 'u-bob', username: 'bob', displayName: 'Bob'),
          deviceId: 'dev-callee-ws',
        );
        final container = harness.createContainer(
          includeCoreSdk: true,
          initialSession: initialSession,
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
        harness.callEvents.add(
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
        verify(() => harness.callKit.reportCallConnected(callId: 'call-ws-direct-1')).called(1);
      },
    );
  });
}
