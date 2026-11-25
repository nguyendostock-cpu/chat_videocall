import 'package:chat_client/app/app_call_coordinator.dart';
import 'package:chat_client/app/app_theme_shell.dart';
import 'package:chat_client/app/router.dart';
import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_gateway.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/features/call/active_sfu_rooms_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/call/pending_call_navigation_provider.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/webrtc_media_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/call/active_sfu_room_banner.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:go_router/go_router.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/call_e2e_harness.dart';
import '../../support/group_call_test_harness.dart';

const AuthSessionDto _kTestSession = AuthSessionDto(
  user: UserProfileDto(id: 'u-local', username: 'local', displayName: 'Local User'),
  deviceId: 'dev-local-1',
);

GoRouter _buildTestRouter() {
  return GoRouter(
    initialLocation: AppRoutes.home,
    routes: <RouteBase>[
      ShellRoute(
        builder: (context, state, child) =>
            AppThemeShell(currentPath: state.uri.path, child: child),
        routes: <RouteBase>[
          GoRoute(
            path: AppRoutes.home,
            builder: (_, __) => const Scaffold(body: Center(child: Text('Workspace Home'))),
          ),
          GoRoute(
            path: AppRoutes.call,
            builder: (_, state) {
              final callId = state.pathParameters['callId'] ?? '';
              final isGroup = state.uri.queryParameters['group'] == '1';
              return Scaffold(
                body: Center(child: Text('CallRoute:$callId:group=$isGroup')),
              );
            },
          ),
        ],
      ),
    ],
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(registerCallFallbackValues);

  group('Track C Call Recovery, 2-Way ICE Restart, SFU Rejoin & FGS 41001', () {
    testWidgets(
      '1) ACTIVE_CALL_RECOVERY cold-start hydrates state, sends ICE offer & auto-navigates',
      (tester) async {
        // Arrange
        final harness = CallTestHarness();
        final groupHarness = GroupCallTestHarness();
        final router = _buildTestRouter();
        addTearDown(() async {
          router.dispose();
          await harness.dispose();
          await groupHarness.dispose();
        });

        when(harness.callSdk.getIceServers).thenAnswer(
          (_) async => const IceServersConfigDto(
            ttlSecs: 3600,
            iceServers: <IceServerDto>[
              IceServerDto(urls: <String>['stun:turn.example:3478']),
            ],
          ),
        );
        when(
          () => harness.webRtc.createOffer(
            callId: 'call-rec-1',
            videoEnabled: true,
            iceServers: any(named: 'iceServers'),
          ),
        ).thenAnswer(
          (_) async => const WebRtcSessionResult(
            sdp: 'v=0-cold-start-offer',
            localTextureId: 51,
            remoteTextureId: 52,
          ),
        );
        when(
          () => harness.callSdk.callSendIceRestart(
            callId: 'call-rec-1',
            sdp: 'v=0-cold-start-offer',
            isAnswer: false,
          ),
        ).thenAnswer((_) async {});
        when(() => harness.coreSdk.listConversations(limit: 50)).thenAnswer(
          (_) async => const <ConversationSummaryDto>[
            ConversationSummaryDto(
              id: 'conv-dm-1',
              isGroup: false,
              title: 'An Nguyễn',
              unreadCount: 0,
            ),
          ],
        );

        final container = harness.createContainer(
          includeCoreSdk: true,
          initialSession: _kTestSession,
          extraOverrides: <Override>[
            sfuCallGatewayProvider.overrideWithValue(groupHarness.gateway),
            appRouterProvider.overrideWithValue(router),
          ],
        );
        addTearDown(container.dispose);
        final convSub = container.listen(conversationListProvider, (_, __) {});
        addTearDown(convSub.close);
        await container.read(conversationListProvider.future);

        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: AppCallCoordinator(
              child: MaterialApp.router(theme: AppTheme.light(), routerConfig: router),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(find.text('Workspace Home'), findsOneWidget);

        // Act: Cold-start ACTIVE_CALL_RECOVERY arrives with raw UUID peer name
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-rec-1',
            eventType: 'ACTIVE_CALL_RECOVERY',
            payloadJson: '{"conversation_id":"conv-dm-1",'
                '"peer_user_id":"u-an",'
                '"peer_display_name":"550e8400-e29b-41d4-a716-446655440000",'
                '"media_kind":"VIDEO",'
                '"role":"CALLER",'
                '"phase":"RECONNECTING",'
                '"started_at_ms":1700000000000,'
                '"answered_at_ms":1700000005000,'
                '"grace_remaining_secs":16}',
          ),
        );
        await tester.pumpAndSettle();

        // Assert
        final state = container.read(callControllerProvider);
        expect(state.callId, 'call-rec-1');
        expect(state.conversationId, 'conv-dm-1');
        expect(state.peerUserId, 'u-an');
        expect(state.peerDisplayName, 'An Nguyễn');
        expect(state.mediaKind, CallMediaKind.video);
        expect(state.phase, CallUiPhase.reconnecting);
        expect(state.peerReconnecting, isFalse);
        expect(state.graceTimeoutSecs, 16);
        expect(state.isIncoming, isFalse);
        expect(state.connectedAtMs, 1700000005000);
        expect(state.localTextureId, 51);
        expect(state.remoteTextureId, 52);

        verify(harness.callSdk.getIceServers).called(1);
        verify(
          () => harness.webRtc.createOffer(
            callId: 'call-rec-1',
            videoEnabled: true,
            iceServers: any(named: 'iceServers'),
          ),
        ).called(1);
        verify(
          () => harness.callSdk.callSendIceRestart(
            callId: 'call-rec-1',
            sdp: 'v=0-cold-start-offer',
            isAnswer: false,
          ),
        ).called(1);
        verify(
          () => harness.androidCall.startCallForegroundService(
            callId: 'call-rec-1',
            hasVideo: true,
            callerName: 'An Nguyễn',
          ),
        ).called(1);
        expect(currentRouterUri(router).path, '/calls/call-rec-1');
        expect(find.text('CallRoute:call-rec-1:group=false'), findsOneWidget);
      },
    );

    test(
      '2) PEER_RECONNECTING -> inbound ICE_RESTART offer sends answer & restores Active',
      () async {
        // Arrange
        final harness = CallTestHarness();
        addTearDown(harness.dispose);

        when(harness.callSdk.getIceServers).thenAnswer(
          (_) async => const IceServersConfigDto(ttlSecs: 3600, iceServers: <IceServerDto>[]),
        );
        when(
          () => harness.webRtc.createOffer(
            callId: any(named: 'callId'),
            videoEnabled: true,
            iceServers: any(named: 'iceServers'),
          ),
        ).thenAnswer(
          (_) async => const WebRtcSessionResult(
            sdp: 'v=0-initial',
            localTextureId: 10,
            remoteTextureId: 20,
          ),
        );
        when(
          () => harness.callSdk.callStart1to1(
            conversationId: 'conv-2',
            mediaKind: CallMediaKindDto.video,
            sdpOffer: 'v=0-initial',
          ),
        ).thenAnswer((_) async => 'call-peer-b');
        when(
          () => harness.webRtc.setRemoteDescription(
            callId: 'call-peer-b',
            sdp: any(named: 'sdp'),
            isOffer: any(named: 'isOffer'),
          ),
        ).thenAnswer((_) async {});
        when(
          () => harness.webRtc.createIceRestartAnswer(
            callId: 'call-peer-b',
            remoteSdpOffer: 'v=0-peer-restart-offer',
          ),
        ).thenAnswer((_) async => 'v=0-peer-restart-answer');
        when(
          () => harness.callSdk.callSendIceRestart(
            callId: 'call-peer-b',
            sdp: 'v=0-peer-restart-answer',
            isAnswer: true,
          ),
        ).thenAnswer((_) async {});

        final container = harness.createContainer(initialSession: _kTestSession);
        addTearDown(container.dispose);
        final sub = container.listen(callControllerProvider, (_, __) {});
        addTearDown(sub.close);

        await container.read(callControllerProvider.notifier).startOutgoingCall(
              conversationId: 'conv-2',
              peerUserId: 'u-a',
              peerDisplayName: 'Minh',
              mediaKind: CallMediaKind.video,
            );
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-peer-b',
            eventType: 'ANSWER',
            payloadJson: '{"sdp_answer":"v=0-ans"}',
          ),
        );
        await Future<void>.delayed(Duration.zero);
        expect(container.read(callControllerProvider).phase, CallUiPhase.active);

        // Act 1: Peer A drops WS -> Server sends PEER_RECONNECTING
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-peer-b',
            eventType: 'PEER_RECONNECTING',
            payloadJson: '{"disconnected_user_id":"u-a","grace_timeout_secs":20}',
          ),
        );
        await Future<void>.delayed(Duration.zero);

        final reconnecting = container.read(callControllerProvider);
        expect(reconnecting.phase, CallUiPhase.reconnecting);
        expect(reconnecting.peerReconnecting, isTrue);
        expect(reconnecting.graceTimeoutSecs, 20);
        expect(reconnecting.localTextureId, 10);
        expect(reconnecting.remoteTextureId, 20);

        // Act 2: Peer B receives ICE_RESTART offer (is_answer: false)
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-peer-b',
            eventType: 'ICE_RESTART',
            payloadJson: '{"sdp":"v=0-peer-restart-offer","is_answer":false}',
          ),
        );
        await Future<void>.delayed(Duration.zero);

        // Assert 2: Answer sent, textures preserved, back to Active
        final restored = container.read(callControllerProvider);
        expect(restored.phase, CallUiPhase.active);
        expect(restored.peerReconnecting, isFalse);
        expect(restored.graceTimeoutSecs, isNull);
        expect(restored.localTextureId, 10);
        expect(restored.remoteTextureId, 20);

        verify(
          () => harness.webRtc.setRemoteDescription(
            callId: 'call-peer-b',
            sdp: 'v=0-peer-restart-offer',
            isOffer: true,
          ),
        ).called(1);
        verify(
          () => harness.webRtc.createIceRestartAnswer(
            callId: 'call-peer-b',
            remoteSdpOffer: 'v=0-peer-restart-offer',
          ),
        ).called(1);
        verify(
          () => harness.callSdk.callSendIceRestart(
            callId: 'call-peer-b',
            sdp: 'v=0-peer-restart-answer',
            isAnswer: true,
          ),
        ).called(1);
      },
    );

    test(
      '3) WS_RECONNECTED_DURING_CALL triggers ICE restart & ICE_RESTART answer restores Active',
      () async {
        // Arrange
        final harness = CallTestHarness();
        addTearDown(harness.dispose);

        when(harness.callSdk.getIceServers).thenAnswer(
          (_) async => const IceServersConfigDto(ttlSecs: 3600, iceServers: <IceServerDto>[]),
        );
        when(
          () => harness.webRtc.createOffer(
            callId: any(named: 'callId'),
            videoEnabled: false,
            iceServers: any(named: 'iceServers'),
          ),
        ).thenAnswer((_) async => const WebRtcSessionResult(sdp: 'v=0-audio-offer'));
        when(
          () => harness.callSdk.callStart1to1(
            conversationId: 'conv-3',
            mediaKind: CallMediaKindDto.audio,
            sdpOffer: 'v=0-audio-offer',
          ),
        ).thenAnswer((_) async => 'call-ws-rec');
        when(
          () => harness.webRtc.setRemoteDescription(
            callId: 'call-ws-rec',
            sdp: any(named: 'sdp'),
            isOffer: false,
          ),
        ).thenAnswer((_) async {});
        when(() => harness.webRtc.createIceRestartOffer(callId: 'call-ws-rec'))
            .thenAnswer((_) async => 'v=0-ws-restart-offer');
        when(
          () => harness.callSdk.callSendIceRestart(
            callId: 'call-ws-rec',
            sdp: 'v=0-ws-restart-offer',
            isAnswer: false,
          ),
        ).thenAnswer((_) async {});

        final container = harness.createContainer(initialSession: _kTestSession);
        addTearDown(container.dispose);
        final sub = container.listen(callControllerProvider, (_, __) {});
        addTearDown(sub.close);

        await container.read(callControllerProvider.notifier).startOutgoingCall(
              conversationId: 'conv-3',
              peerUserId: 'u-b',
              peerDisplayName: 'Lan',
              mediaKind: CallMediaKind.audio,
            );
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-ws-rec',
            eventType: 'MEDIA_CONNECTED',
            payloadJson: '{}',
          ),
        );
        await Future<void>.delayed(Duration.zero);

        // Act 1: WS reconnects while call is live -> triggers ICE restart
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-ws-rec',
            eventType: 'WS_RECONNECTED_DURING_CALL',
            payloadJson: '{"phase":"RECONNECTING","grace_remaining_secs":18}',
          ),
        );
        await Future<void>.delayed(Duration.zero);

        expect(container.read(callControllerProvider).phase, CallUiPhase.reconnecting);
        verify(
          () => harness.callSdk.callSendIceRestart(
            callId: 'call-ws-rec',
            sdp: 'v=0-ws-restart-offer',
            isAnswer: false,
          ),
        ).called(1);

        // Act 2: Recovery Answer arrives (is_answer: true) -> transitions back to Active
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-ws-rec',
            eventType: 'ICE_RESTART',
            payloadJson: '{"sdp":"v=0-ws-restart-answer","is_answer":true}',
          ),
        );
        await Future<void>.delayed(Duration.zero);

        final active = container.read(callControllerProvider);
        expect(active.phase, CallUiPhase.active);
        expect(active.peerReconnecting, isFalse);
        expect(active.graceTimeoutSecs, isNull);
        verify(
          () => harness.webRtc.setRemoteDescription(
            callId: 'call-ws-rec',
            sdp: 'v=0-ws-restart-answer',
            isOffer: false,
          ),
        ).called(1);
        verify(() => harness.callKit.reportCallConnected(callId: 'call-ws-rec')).called(2);
      },
    );

    testWidgets(
      '4) ACTIVE_SFU_ROOM_AVAILABLE renders banner without auto-join, handles Dismiss & Rejoin',
      (tester) async {
        // Arrange
        final harness = CallTestHarness();
        final groupHarness = GroupCallTestHarness();
        final router = _buildTestRouter();
        addTearDown(() async {
          router.dispose();
          await harness.dispose();
          await groupHarness.dispose();
        });

        when(
          () => groupHarness.gateway.joinGroupCall(
            conversationId: 'conv-sfu-2',
            videoEnabled: true,
          ),
        ).thenAnswer(
          (_) async => const SfuJoinInfo(
            callId: 'sfu-room-2',
            roomId: 'sfu-room-2',
            sfuSignalingEndpoint: 'wss://sfu.local',
            callJoinToken: 'jwt-sfu-2',
            participantUserIds: <String>['u-local', 'u-peer-1', 'u-peer-2'],
          ),
        );

        var nextTex = 10;
        when(
          () => harness.webRtc.createRendererTexture(
            width: any(named: 'width'),
            height: any(named: 'height'),
          ),
        ).thenAnswer((_) async => nextTex++);
        when(() => harness.webRtc.disposeRendererTextures(any())).thenAnswer((_) async {});

        final container = harness.createContainer(
          includeCoreSdk: true,
          initialSession: _kTestSession,
          extraOverrides: <Override>[
            sfuCallGatewayProvider.overrideWithValue(groupHarness.gateway),
            appRouterProvider.overrideWithValue(router),
          ],
        );
        addTearDown(container.dispose);

        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: AppCallCoordinator(
              child: MaterialApp.router(theme: AppTheme.light(), routerConfig: router),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Act 1: Emit ACTIVE_SFU_ROOM_AVAILABLE -> banner appears, NO auto-join
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'sfu-room-1',
            eventType: 'ACTIVE_SFU_ROOM_AVAILABLE',
            payloadJson: '{"rooms":[{"room_id":"sfu-room-1","conversation_id":"conv-sfu-1",'
                '"room_title":"Nhóm Backend","participant_count":5,"sframe_required":false}]}',
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(ActiveSfuRoomBanner), findsOneWidget);
        expect(find.text(L10nKeys.resolve(L10nKeys.callSfuRejoinBanner)), findsOneWidget);
        expect(find.text('Nhóm Backend (5/16)'), findsOneWidget);
        expect(container.read(groupCallControllerProvider).phase, GroupCallPhase.idle);
        verifyNever(
          () => groupHarness.gateway.joinGroupCall(
            conversationId: any(named: 'conversationId'),
            videoEnabled: any(named: 'videoEnabled'),
          ),
        );

        // Act 2: Tap Dismiss -> hides banner without joining
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callSfuRejoinDismiss)));
        await tester.pumpAndSettle();
        expect(find.byType(ActiveSfuRoomBanner), findsNothing);
        expect(container.read(activeSfuRoomsProvider), isEmpty);

        // Act 3: New SFU prompt -> tap Rejoin -> joins SFU & navigates to /calls/sfu-room-2?group=1
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'sfu-room-2',
            eventType: 'ACTIVE_SFU_ROOM_AVAILABLE',
            payloadJson: '{"rooms":[{"room_id":"sfu-room-2","conversation_id":"conv-sfu-2",'
                '"room_title":"Nhóm Mobile","participant_count":3,"sframe_required":true}]}',
          ),
        );
        await tester.pumpAndSettle();
        expect(find.byType(ActiveSfuRoomBanner), findsOneWidget);

        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callSfuRejoinAction)));
        await tester.pumpAndSettle();

        expect(container.read(groupCallControllerProvider).phase, GroupCallPhase.active);
        expect(container.read(activeSfuRoomsProvider), isEmpty);
        expect(
          currentRouterUri(router).toString(),
          '/calls/sfu-room-2?group=1',
        );
        expect(find.text('CallRoute:sfu-room-2:group=true'), findsOneWidget);
        verify(
          () => groupHarness.gateway.joinGroupCall(
            conversationId: 'conv-sfu-2',
            videoEnabled: true,
          ),
        ).called(1);
        verify(
          () => harness.androidCall.startCallForegroundService(
            callId: 'sfu-room-2',
            hasVideo: true,
            callerName: 'Local User',
            isGroup: true,
          ),
        ).called(1);

        await container.read(groupCallControllerProvider.notifier).leaveCall();
        await tester.pumpAndSettle();
      },
    );

    testWidgets(
      '5) active_call_opened opens 1-1 & SFU routes; minimized active->reconnecting stays on Home',
      (tester) async {
        // Arrange
        final harness = CallTestHarness();
        final groupHarness = GroupCallTestHarness();
        final router = _buildTestRouter();
        addTearDown(() async {
          router.dispose();
          await harness.dispose();
          await groupHarness.dispose();
        });

        final container = harness.createContainer(
          includeCoreSdk: true,
          initialSession: _kTestSession,
          extraOverrides: <Override>[
            sfuCallGatewayProvider.overrideWithValue(groupHarness.gateway),
            appRouterProvider.overrideWithValue(router),
          ],
        );
        addTearDown(container.dispose);

        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: AppCallCoordinator(
              child: MaterialApp.router(theme: AppTheme.light(), routerConfig: router),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Act 1: Tap FGS notification 41001 for 1-1 call
        harness.androidEvents.add(
          const AndroidCallEvent(
            kind: AndroidCallEventKind.activeCallOpened,
            callId: 'call-notif-1',
            isGroup: false,
          ),
        );
        await tester.pumpAndSettle();

        expect(currentRouterUri(router).toString(), '/calls/call-notif-1');
        expect(find.text('CallRoute:call-notif-1:group=false'), findsOneWidget);
        expect(container.read(pendingCallNavigationProvider), isNull);

        // Act 2: Tap FGS notification 41001 for SFU group call while 1-1 controller is idle
        router.go(AppRoutes.home);
        await tester.pumpAndSettle();

        harness.androidEvents.add(
          const AndroidCallEvent(
            kind: AndroidCallEventKind.activeCallOpened,
            callId: 'sfu-notif-9',
            isGroup: true,
          ),
        );
        await tester.pumpAndSettle();

        expect(
          currentRouterUri(router).toString(),
          '/calls/sfu-notif-9?group=1',
        );
        expect(find.text('CallRoute:sfu-notif-9:group=true'), findsOneWidget);

        // Act 3: Minimized active -> reconnecting (PEER_RECONNECTING) must stay on Home
        when(harness.callSdk.getIceServers).thenAnswer(
          (_) async => const IceServersConfigDto(ttlSecs: 3600, iceServers: <IceServerDto>[]),
        );
        when(
          () => harness.webRtc.createOffer(
            callId: any(named: 'callId'),
            videoEnabled: false,
            iceServers: any(named: 'iceServers'),
          ),
        ).thenAnswer((_) async => const WebRtcSessionResult(sdp: 'v=0-min'));
        when(
          () => harness.callSdk.callStart1to1(
            conversationId: 'conv-min',
            mediaKind: CallMediaKindDto.audio,
            sdpOffer: 'v=0-min',
          ),
        ).thenAnswer((_) async => 'call-min-1');

        router.go(AppRoutes.home);
        await tester.pump();
        await container.read(callControllerProvider.notifier).startOutgoingCall(
              conversationId: 'conv-min',
              peerUserId: 'u-peer',
              peerDisplayName: 'Peer',
              mediaKind: CallMediaKind.audio,
            );
        await tester.pump();
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-min-1',
            eventType: 'MEDIA_CONNECTED',
            payloadJson: '{}',
          ),
        );
        await tester.pump();

        // User minimizes call back to Home
        router.go(AppRoutes.home);
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));
        expect(currentRouterUri(router).path, AppRoutes.home);

        // Peer disconnects -> active -> reconnecting must NOT force-navigate back to /calls/
        harness.callEvents.add(
          const CallSignalEventDto(
            callId: 'call-min-1',
            eventType: 'PEER_RECONNECTING',
            payloadJson: '{"disconnected_user_id":"u-peer","grace_timeout_secs":20}',
          ),
        );
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 50));
        expect(container.read(callControllerProvider).phase, CallUiPhase.reconnecting);
        expect(currentRouterUri(router).path, AppRoutes.home);
      },
    );
  });
}
