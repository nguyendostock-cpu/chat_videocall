import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/pages/call/call_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_call_action_button.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/call/call_event_bubble.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:go_router/go_router.dart';

class _FakeConversationListController extends ConversationListController {
  _FakeConversationListController(this._items);

  final List<ConversationSummaryDto> _items;

  @override
  Future<List<ConversationSummaryDto>> build() async => _items;
}

class _FakeCallController extends CallController {
  _FakeCallController(this.initialView);

  final CallSessionView initialView;
  bool acceptedWithVideo = false;
  bool declined = false;
  bool micToggled = false;
  bool cameraToggled = false;
  bool flippedCamera = false;
  bool audioRouted = false;
  bool hungUp = false;
  bool dismissed = false;
  int redialCount = 0;
  String? lastRedialConversationId;
  CallMediaKind? lastRedialMediaKind;

  @override
  CallSessionView build() => initialView;

  void emitState(CallSessionView next) {
    state = next;
  }

  @override
  Future<String?> startOutgoingCall({
    required String conversationId,
    required String peerUserId,
    required String peerDisplayName,
    required CallMediaKind mediaKind,
  }) async {
    redialCount++;
    lastRedialConversationId = conversationId;
    lastRedialMediaKind = mediaKind;
    state = CallSessionView(
      callId: 'call-redial-$redialCount',
      conversationId: conversationId,
      peerUserId: peerUserId,
      peerDisplayName: peerDisplayName,
      mediaKind: mediaKind,
      phase: CallUiPhase.outgoingRinging,
      isIncoming: false,
      controls: CallMediaControlsState(cameraEnabled: mediaKind == CallMediaKind.video),
    );
    return state.callId;
  }

  @override
  Future<void> acceptIncomingCall({required bool withVideo}) async {
    acceptedWithVideo = withVideo;
  }

  @override
  Future<void> declineIncomingCall({String reason = 'DECLINED'}) async {
    declined = true;
  }

  @override
  Future<void> toggleMic() async {
    micToggled = true;
  }

  @override
  Future<void> toggleCamera() async {
    cameraToggled = true;
  }

  @override
  Future<void> flipCamera() async {
    flippedCamera = true;
  }

  @override
  Future<void> cycleAudioRoute() async {
    audioRouted = true;
  }

  @override
  Future<void> hangup({String reason = 'NORMAL'}) async {
    hungUp = true;
  }

  @override
  void dismissEndedCall() {
    dismissed = true;
    state = CallSessionView.idle();
  }
}

void main() {
  group('CallPage Widget', () {
    testWidgets('should render incoming call accept audio, accept video, and decline actions', (
      tester,
    ) async {
      // Arrange
      final fakeController = _FakeCallController(
        const CallSessionView(
          callId: 'call-1',
          conversationId: 'conv-1',
          peerUserId: 'u-alice',
          peerDisplayName: 'Alice Nguyễn',
          mediaKind: CallMediaKind.video,
          phase: CallUiPhase.incomingRinging,
          isIncoming: true,
          controls: CallMediaControlsState(cameraEnabled: true),
        ),
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: [callControllerProvider.overrideWith(() => fakeController)],
          child: const MaterialApp(home: CallPage(callId: 'call-1')),
        ),
      );

      // Assert incoming UI
      expect(find.text('Alice Nguyễn'), findsOneWidget);
      expect(find.text(L10nKeys.resolve(L10nKeys.callActionAcceptAudio)), findsOneWidget);
      expect(find.text(L10nKeys.resolve(L10nKeys.callActionAcceptVideo)), findsOneWidget);
      expect(find.text(L10nKeys.resolve(L10nKeys.callActionDecline)), findsOneWidget);

      // Act
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionAcceptVideo)));
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionDecline)));

      // Assert
      expect(fakeController.acceptedWithVideo, isTrue);
      expect(fakeController.declined, isTrue);
    });

    testWidgets(
      'should render Texture widgets, Audio-First banner, ICE Reconnecting banner, and controls',
      (tester) async {
        // Arrange: active call with remote/local textures + reconnecting
        final activeController = _FakeCallController(
          const CallSessionView(
            callId: 'call-2',
            conversationId: 'conv-2',
            peerUserId: 'u-bob',
            peerDisplayName: 'Bob Trần',
            mediaKind: CallMediaKind.video,
            phase: CallUiPhase.reconnecting,
            isIncoming: false,
            localTextureId: 101,
            remoteTextureId: 202,
            controls: CallMediaControlsState(cameraEnabled: true),
            remoteMedia: RemoteCallMediaState(cameraEnabled: true),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [callControllerProvider.overrideWith(() => activeController)],
            child: const MaterialApp(home: CallPage(callId: 'call-2')),
          ),
        );

        // Assert zero-copy Texture widgets & ICE Reconnecting banner
        expect(find.byType(Texture), findsNWidgets(2));
        expect(find.text(L10nKeys.resolve(L10nKeys.callReconnectingBanner)), findsWidgets);

        // Act: tap controls
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionMute)));
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionFlipCamera)));
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionRouteEarpiece)));
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionHangup)));

        expect(activeController.micToggled, isTrue);
        expect(activeController.flippedCamera, isTrue);
        expect(activeController.audioRouted, isTrue);
        expect(activeController.hungUp, isTrue);
      },
    );

    testWidgets('should display Audio-First fallback banner and pause video textures', (
      tester,
    ) async {
      // Arrange Audio-First Fallback active
      final fallbackController = _FakeCallController(
        const CallSessionView(
          callId: 'call-2',
          conversationId: 'conv-2',
          peerUserId: 'u-bob',
          peerDisplayName: 'Bob Trần',
          mediaKind: CallMediaKind.video,
          phase: CallUiPhase.active,
          isIncoming: false,
          localTextureId: 101,
          remoteTextureId: 202,
          controls: CallMediaControlsState(cameraEnabled: true, audioFirstFallbackActive: true),
          remoteMedia: RemoteCallMediaState(cameraEnabled: true),
        ),
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: [callControllerProvider.overrideWith(() => fallbackController)],
          child: const MaterialApp(home: CallPage(callId: 'call-2')),
        ),
      );

      // Assert Audio-First banner shown and Textures paused
      expect(find.text(L10nKeys.resolve(L10nKeys.callAudioFirstBanner)), findsOneWidget);
      expect(find.byType(Texture), findsNothing);
    });

    testWidgets(
      'should never expose raw callId after tapping Close even when dismissEndedCall sets idle',
      (tester) async {
        // Arrange
        const rawCallUuid = '7f6d9e8c-1234-4a5b-9c8d-112233445566';
        final controller = _FakeCallController(
          const CallSessionView(
            callId: rawCallUuid,
            conversationId: 'conv-minh',
            peerUserId: 'u-minh',
            peerDisplayName: 'Minh Châu',
            mediaKind: CallMediaKind.audio,
            phase: CallUiPhase.ended,
            isIncoming: false,
            connectedAtMs: 1000,
            endedAtMs: 66000,
            controls: CallMediaControlsState(),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [callControllerProvider.overrideWith(() => controller)],
            child: const MaterialApp(home: CallPage(callId: rawCallUuid)),
          ),
        );
        await tester.pump();

        expect(find.text('Minh Châu'), findsOneWidget);
        expect(find.textContaining(rawCallUuid), findsNothing);
        expect(
          find.text(
            L10nKeys.resolveParams(L10nKeys.callEndedDurationLabel, const <String, String>{
              'duration': '01:05',
            }),
          ),
          findsOneWidget,
        );

        // Act: Tap Close -> dismissEndedCall() resets controller state to idle
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionClose)));
        await tester.pumpAndSettle();

        // Assert: cached peer name stays visible, never raw UUID or 'Call'
        expect(controller.dismissed, isTrue);
        expect(find.text('Minh Châu'), findsOneWidget);
        expect(find.textContaining(rawCallUuid), findsNothing);
        expect(find.text('Call'), findsNothing);
      },
    );

    testWidgets('should navigate to chat room or home on Close when GoRouter cannot pop', (
      tester,
    ) async {
      // Arrange 1: conversationId present -> navigates to /conversations/:id
      const rawCallUuid = '11111111-2222-3333-4444-555555555555';
      final convController = _FakeCallController(
        const CallSessionView(
          callId: rawCallUuid,
          conversationId: 'conv-direct-9',
          peerUserId: 'u-lan',
          peerDisplayName: 'Lan Anh',
          mediaKind: CallMediaKind.audio,
          phase: CallUiPhase.ended,
          isIncoming: false,
          controls: CallMediaControlsState(),
        ),
      );
      final router = GoRouter(
        initialLocation: AppRoutes.callPath(rawCallUuid),
        routes: <RouteBase>[
          GoRoute(
            path: AppRoutes.home,
            builder: (_, __) => const Scaffold(body: Text('HOME_ROUTE')),
          ),
          GoRoute(
            path: AppRoutes.chatRoom,
            builder: (_, state) =>
                Scaffold(body: Text('CHAT_ROUTE:${state.pathParameters['conversationId']}')),
          ),
          GoRoute(
            path: AppRoutes.call,
            builder: (_, state) => CallPage(callId: state.pathParameters['callId'] ?? ''),
          ),
        ],
      );
      addTearDown(router.dispose);

      await tester.pumpWidget(
        ProviderScope(
          overrides: [callControllerProvider.overrideWith(() => convController)],
          child: MaterialApp.router(routerConfig: router),
        ),
      );
      await tester.pumpAndSettle();

      // Act 1
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionClose)));
      await tester.pumpAndSettle();

      // Assert 1
      expect(find.text('CHAT_ROUTE:conv-direct-9'), findsOneWidget);
      expect(find.textContaining(rawCallUuid), findsNothing);

      // Arrange 2: empty conversationId -> falls back to AppRoutes.home
      final homeController = _FakeCallController(
        const CallSessionView(
          callId: rawCallUuid,
          conversationId: '',
          peerUserId: '',
          peerDisplayName: '',
          mediaKind: CallMediaKind.audio,
          phase: CallUiPhase.ended,
          isIncoming: false,
          controls: CallMediaControlsState(),
        ),
      );
      final homeRouter = GoRouter(
        initialLocation: AppRoutes.callPath(rawCallUuid),
        routes: <RouteBase>[
          GoRoute(
            path: AppRoutes.home,
            builder: (_, __) => const Scaffold(body: Text('HOME_ROUTE')),
          ),
          GoRoute(
            path: AppRoutes.call,
            builder: (_, state) => CallPage(callId: state.pathParameters['callId'] ?? ''),
          ),
        ],
      );
      addTearDown(homeRouter.dispose);

      await tester.pumpWidget(
        ProviderScope(
          key: const ValueKey<String>('home-fallback-scope'),
          overrides: [callControllerProvider.overrideWith(() => homeController)],
          child: MaterialApp.router(routerConfig: homeRouter),
        ),
      );
      await tester.pumpAndSettle();

      // Act 2
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionClose)));
      await tester.pumpAndSettle();

      // Assert 2
      expect(find.text('HOME_ROUTE'), findsOneWidget);
    });

    testWidgets(
      'should auto-close 1.5s after active -> ended and allow Redial to cancel auto-close',
      (tester) async {
        // Arrange 1: active -> ended triggers auto-close after 1500ms
        final autoCloseController = _FakeCallController(
          const CallSessionView(
            callId: 'call-auto-1',
            conversationId: 'conv-auto',
            peerUserId: 'u-an',
            peerDisplayName: 'An Phạm',
            mediaKind: CallMediaKind.audio,
            phase: CallUiPhase.active,
            isIncoming: false,
            controls: CallMediaControlsState(),
          ),
        );
        final router = GoRouter(
          initialLocation: AppRoutes.callPath('call-auto-1'),
          routes: <RouteBase>[
            GoRoute(
              path: AppRoutes.chatRoom,
              builder: (_, state) =>
                  Scaffold(body: Text('ROOM:${state.pathParameters['conversationId']}')),
            ),
            GoRoute(
              path: AppRoutes.call,
              builder: (_, state) => CallPage(callId: state.pathParameters['callId'] ?? ''),
            ),
          ],
        );
        addTearDown(router.dispose);

        await tester.pumpWidget(
          ProviderScope(
            overrides: [callControllerProvider.overrideWith(() => autoCloseController)],
            child: MaterialApp.router(routerConfig: router),
          ),
        );
        await tester.pump();

        // Transition live -> ended
        autoCloseController.emitState(
          autoCloseController.state.copyWith(phase: CallUiPhase.ended, endReason: 'NORMAL'),
        );
        await tester.pump();
        expect(find.text(L10nKeys.resolve(L10nKeys.callPhaseReturning)), findsOneWidget);

        // Advance past 1500ms auto-close delay
        await tester.pump(const Duration(milliseconds: 1600));
        await tester.pumpAndSettle();
        expect(find.text('ROOM:conv-auto'), findsOneWidget);

        // Arrange 2: Redial cancels auto-close and calls startOutgoingCall
        final redialController = _FakeCallController(
          const CallSessionView(
            callId: 'call-redial-src',
            conversationId: 'conv-redial',
            peerUserId: 'u-binh',
            peerDisplayName: 'Bình Lê',
            mediaKind: CallMediaKind.video,
            phase: CallUiPhase.active,
            isIncoming: false,
            controls: CallMediaControlsState(cameraEnabled: true),
          ),
        );
        final redialRouter = GoRouter(
          initialLocation: AppRoutes.callPath('call-redial-src'),
          routes: <RouteBase>[
            GoRoute(
              path: AppRoutes.chatRoom,
              builder: (_, __) => const Scaffold(body: Text('SHOULD_NOT_NAVIGATE')),
            ),
            GoRoute(
              path: AppRoutes.call,
              builder: (_, state) => CallPage(callId: state.pathParameters['callId'] ?? ''),
            ),
          ],
        );
        addTearDown(redialRouter.dispose);

        await tester.pumpWidget(
          ProviderScope(
            key: const ValueKey<String>('redial-scope'),
            overrides: [callControllerProvider.overrideWith(() => redialController)],
            child: MaterialApp.router(routerConfig: redialRouter),
          ),
        );
        await tester.pump();

        redialController.emitState(
          redialController.state.copyWith(phase: CallUiPhase.ended, endReason: 'NORMAL'),
        );
        await tester.pump();

        // Act: tap Redial before 1500ms elapses
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionRedial)));
        await tester.pump(const Duration(milliseconds: 2000));

        // Assert: stayed on CallPage in outgoingRinging and redial invoked
        expect(redialController.redialCount, 1);
        expect(redialController.lastRedialConversationId, 'conv-redial');
        expect(redialController.lastRedialMediaKind, CallMediaKind.video);
        expect(find.byType(CallPage), findsOneWidget);
        expect(find.text('SHOULD_NOT_NAVIGATE'), findsNothing);
      },
    );

    testWidgets('should display live call duration ticker during active call', (tester) async {
      // Arrange
      final activeController = _FakeCallController(
        const CallSessionView(
          callId: 'call-timer-1',
          conversationId: 'conv-timer',
          peerUserId: 'u-chi',
          peerDisplayName: 'Chi Võ',
          mediaKind: CallMediaKind.audio,
          phase: CallUiPhase.active,
          isIncoming: false,
          controls: CallMediaControlsState(),
        ),
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: [callControllerProvider.overrideWith(() => activeController)],
          child: const MaterialApp(home: CallPage(callId: 'call-timer-1')),
        ),
      );

      // Assert initial 00:00 then advances to 00:03 after 3 seconds
      expect(find.text('00:00'), findsWidgets);
      await tester.pump(const Duration(seconds: 3));
      expect(find.text('00:03'), findsWidgets);
    });

    testWidgets(
      'should resolve clean peer title from conversationListProvider when peerDisplayName is UUID',
      (tester) async {
        // Arrange
        const rawUuid = '99999999-8888-4777-8666-555555555555';
        final controller = _FakeCallController(
          const CallSessionView(
            callId: rawUuid,
            conversationId: 'conv-clean-title',
            peerUserId: rawUuid,
            peerDisplayName: rawUuid,
            mediaKind: CallMediaKind.audio,
            phase: CallUiPhase.incomingRinging,
            isIncoming: true,
            controls: CallMediaControlsState(),
          ),
        );
        final convList = _FakeConversationListController(const <ConversationSummaryDto>[
          ConversationSummaryDto(
            id: 'conv-clean-title',
            isGroup: false,
            title: 'Hoàng Nam',
            unreadCount: 0,
          ),
        ]);

        await tester.pumpWidget(
          ProviderScope(
            overrides: [
              callControllerProvider.overrideWith(() => controller),
              conversationListProvider.overrideWith(() => convList),
            ],
            child: Consumer(
              builder: (context, ref, _) {
                ref.watch(conversationListProvider);
                return const MaterialApp(home: CallPage(callId: rawUuid));
              },
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Assert
        expect(find.text('Hoàng Nam'), findsOneWidget);
        expect(find.textContaining(rawUuid), findsNothing);
      },
    );

    testWidgets('CallEventBubble should render completed and missed call events', (tester) async {
      // Arrange
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: Column(
              children: <Widget>[
                CallEventBubble(rawBody: '{"outcome":"completed","duration_secs":75}'),
                CallEventBubble(rawBody: 'MISSED'),
              ],
            ),
          ),
        ),
      );

      // Assert
      expect(find.text('Cuộc gọi · 01:15'), findsOneWidget);
      expect(find.text('Cuộc gọi nhỡ'), findsOneWidget);
    });

    testWidgets(
      'should display remote media badges on CallVideoSurface without altering local controls',
      (tester) async {
        // Arrange: peer muted mic and turned off camera while local mic/camera stay on
        final controller = _FakeCallController(
          const CallSessionView(
            callId: 'call-remote-1',
            conversationId: 'conv-remote',
            peerUserId: 'u-peer',
            peerDisplayName: 'Lan Phương',
            mediaKind: CallMediaKind.video,
            phase: CallUiPhase.active,
            isIncoming: false,
            localTextureId: 101,
            remoteTextureId: 202,
            controls: CallMediaControlsState(cameraEnabled: true),
            remoteMedia: RemoteCallMediaState(micMuted: true),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [callControllerProvider.overrideWith(() => controller)],
            child: const MaterialApp(home: CallPage(callId: 'call-remote-1')),
          ),
        );
        await tester.pump();

        // Assert: remote badges shown, remote texture hidden, local PiP texture + controls intact
        expect(find.text(L10nKeys.resolve(L10nKeys.callRemoteMicMuted)), findsOneWidget);
        expect(find.text(L10nKeys.resolve(L10nKeys.callRemoteCameraOff)), findsOneWidget);
        expect(find.byType(Texture), findsOneWidget);
        expect(find.text(L10nKeys.resolve(L10nKeys.callActionMute)), findsOneWidget);
        expect(find.text(L10nKeys.resolve(L10nKeys.callActionCameraOff)), findsOneWidget);

        // Act: remote peer switches to audio-first fallback
        controller.emitState(
          controller.state.copyWith(
            remoteMedia: const RemoteCallMediaState(
              cameraEnabled: true,
              audioFirstFallbackActive: true,
            ),
          ),
        );
        await tester.pump();

        // Assert: remote audio-first badge shown, local PiP texture remains visible
        expect(find.text(L10nKeys.resolve(L10nKeys.callRemoteAudioFirst)), findsOneWidget);
        expect(find.byType(Texture), findsOneWidget);
      },
    );

    testWidgets('should minimize live CallPage via button and Escape without hangup or dismiss', (
      tester,
    ) async {
      // Arrange
      final controller = _FakeCallController(
        const CallSessionView(
          callId: 'call-min-1',
          conversationId: 'conv-min',
          peerUserId: 'u-min',
          peerDisplayName: 'Khánh Linh',
          mediaKind: CallMediaKind.audio,
          phase: CallUiPhase.active,
          isIncoming: false,
          controls: CallMediaControlsState(),
        ),
      );
      final router = GoRouter(
        initialLocation: AppRoutes.home,
        routes: <RouteBase>[
          GoRoute(
            path: AppRoutes.home,
            builder: (context, __) => Scaffold(
              body: ElevatedButton(
                onPressed: () => context.push(AppRoutes.callPath('call-min-1')),
                child: const Text('OPEN_CALL'),
              ),
            ),
          ),
          GoRoute(
            path: AppRoutes.call,
            builder: (_, state) => CallPage(callId: state.pathParameters['callId'] ?? ''),
          ),
        ],
      );
      addTearDown(router.dispose);

      await tester.pumpWidget(
        ProviderScope(
          overrides: [callControllerProvider.overrideWith(() => controller)],
          child: MaterialApp.router(routerConfig: router),
        ),
      );
      await tester.pumpAndSettle();

      // Act 1: open call then tap minimize button
      await tester.tap(find.text('OPEN_CALL'));
      await tester.pumpAndSettle();
      expect(find.byType(CallPage), findsOneWidget);

      await tester.tap(find.byIcon(Icons.keyboard_arrow_down_rounded));
      await tester.pumpAndSettle();

      // Assert 1: returned to home without hangup or dismiss
      expect(find.text('OPEN_CALL'), findsOneWidget);
      expect(controller.hungUp, isFalse);
      expect(controller.dismissed, isFalse);

      // Act 2: reopen call then press Escape
      await tester.tap(find.text('OPEN_CALL'));
      await tester.pumpAndSettle();
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();

      // Assert 2
      expect(find.text('OPEN_CALL'), findsOneWidget);
      expect(controller.hungUp, isFalse);
      expect(controller.dismissed, isFalse);
    });

    testWidgets(
      'Wave 5: shows callPeerReconnectingBanner with liveRegion and keeps Hangup enabled',
      (tester) async {
        final controller = _FakeCallController(
          const CallSessionView(
            callId: 'call-peer-rec',
            conversationId: 'conv-peer-rec',
            peerUserId: 'u-peer',
            peerDisplayName: 'An Nguyễn',
            mediaKind: CallMediaKind.video,
            phase: CallUiPhase.reconnecting,
            isIncoming: false,
            peerReconnecting: true,
            graceTimeoutSecs: 20,
            controls: CallMediaControlsState(cameraEnabled: true),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [callControllerProvider.overrideWith(() => controller)],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: const CallPage(callId: 'call-peer-rec'),
            ),
          ),
        );
        await tester.pump();

        expect(find.byType(AppNoticeBanner), findsOneWidget);
        expect(find.byType(MaterialBanner), findsNothing);
        expect(
          find.text('${L10nKeys.resolve(L10nKeys.callPeerReconnectingBanner)} (20s)'),
          findsOneWidget,
        );
        final semanticsList = tester.widgetList<Semantics>(find.byType(Semantics));
        expect(semanticsList.any((s) => s.properties.liveRegion == true), isTrue);

        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionHangup)));
        await tester.pump();
        expect(controller.hungUp, isTrue);
      },
    );

    testWidgets(
      'Wave 5: shows callRecoveringLocalBanner with grace timeout in liveRegion AppNoticeBanner',
      (tester) async {
        final controller = _FakeCallController(
          const CallSessionView(
            callId: 'call-local-rec',
            conversationId: 'conv-local-rec',
            peerUserId: 'u-peer',
            peerDisplayName: 'An Nguyễn',
            mediaKind: CallMediaKind.video,
            phase: CallUiPhase.reconnecting,
            isIncoming: false,
            graceTimeoutSecs: 16,
            controls: CallMediaControlsState(cameraEnabled: true),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [callControllerProvider.overrideWith(() => controller)],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: const CallPage(callId: 'call-local-rec'),
            ),
          ),
        );
        await tester.pump();

        final bannerFinder = find.byType(AppNoticeBanner);
        expect(bannerFinder, findsOneWidget);
        expect(find.byType(MaterialBanner), findsNothing);
        expect(tester.widget<AppNoticeBanner>(bannerFinder).liveRegion, isTrue);
        expect(
          find.text('${L10nKeys.resolve(L10nKeys.callRecoveringLocalBanner)} (16s)'),
          findsOneWidget,
        );
        final semanticsList = tester.widgetList<Semantics>(
          find.descendant(of: bannerFinder, matching: find.byType(Semantics)),
        );
        expect(semanticsList.any((s) => s.properties.liveRegion == true), isTrue);
      },
    );

    testWidgets(
      'Wave 5: maps PEER_DISCONNECTED to callEndedPeerDisconnected on CallEndedSummaryCard',
      (tester) async {
        final controller = _FakeCallController(
          const CallSessionView(
            callId: 'call-peer-disc',
            conversationId: 'conv-peer-disc',
            peerUserId: 'u-peer',
            peerDisplayName: 'Minh Kỹ sư',
            mediaKind: CallMediaKind.audio,
            phase: CallUiPhase.ended,
            isIncoming: false,
            endReason: 'PEER_DISCONNECTED',
            controls: CallMediaControlsState(),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [callControllerProvider.overrideWith(() => controller)],
            child: MaterialApp(
              theme: AppTheme.dark(),
              home: const CallPage(callId: 'call-peer-disc'),
            ),
          ),
        );
        await tester.pump();

        expect(find.text(L10nKeys.resolve(L10nKeys.callEndedPeerDisconnected)), findsOneWidget);
        expect(find.text('PEER_DISCONNECTED'), findsNothing);
      },
    );

    testWidgets(
      'Wave 5: fits 5 ActiveCallControlsBar buttons on 1 row at 390x844 with 0 overflow',
      (tester) async {
        tester.view.physicalSize = const Size(390, 844);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = _FakeCallController(
          const CallSessionView(
            callId: 'call-390',
            conversationId: 'conv-390',
            peerUserId: 'u-390',
            peerDisplayName: 'Thanh Hà',
            mediaKind: CallMediaKind.video,
            phase: CallUiPhase.active,
            isIncoming: false,
            errorMessage: 'Cảnh báo kết nối tạm thời',
            controls: CallMediaControlsState(cameraEnabled: true),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [callControllerProvider.overrideWith(() => controller)],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: const CallPage(callId: 'call-390'),
            ),
          ),
        );
        await tester.pump();

        expect(tester.takeException(), isNull);
        expect(find.byType(MaterialBanner), findsNothing);
        expect(find.byType(AppNoticeBanner), findsOneWidget);
        expect(find.text('Cảnh báo kết nối tạm thời'), findsOneWidget);
        expect(find.byType(AppCallControlDock), findsOneWidget);
        final buttons = find.byType(AppCallActionButton);
        expect(buttons, findsNWidgets(5));
        final firstY = tester.getTopLeft(buttons.at(0)).dy;
        for (var i = 1; i < 5; i++) {
          expect(tester.getTopLeft(buttons.at(i)).dy, closeTo(firstY, 0.5));
        }
      },
    );
  });
}
