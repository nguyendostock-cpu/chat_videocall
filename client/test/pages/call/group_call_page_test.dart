import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/call/screen_share_controller.dart';
import 'package:chat_client/pages/call/group_call_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_call_action_button.dart';
import 'package:chat_client/shared/ui/app_empty_state.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_search_field.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/call/invite_third_party_sheet.dart';
import 'package:chat_client/widgets/call/linux_portal_error_dialog.dart';
import 'package:chat_client/widgets/call/macos_tcc_preflight_dialog.dart';
import 'package:chat_client/widgets/call/screen_share_source_dialog.dart';
import 'package:chat_client/widgets/call/screen_share_stage.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:go_router/go_router.dart';

class _FakeGroupCallController extends GroupCallController {
  _FakeGroupCallController(this.initialState);

  final GroupCallSessionState initialState;
  bool micToggled = false;
  bool camToggled = false;
  bool leftCall = false;
  int? lastPage;

  @override
  GroupCallSessionState build() => initialState;

  @override
  Future<void> toggleMic() async => micToggled = true;

  @override
  Future<void> toggleCamera() async => camToggled = true;

  @override
  Future<void> leaveCall() async => leftCall = true;

  @override
  void setPage(int page) {
    lastPage = page;
    state = state.copyWith(currentPage: page);
  }

  @override
  void setViewportProfile(SfuViewportProfile profile) {
    state = state.copyWith(viewportProfile: profile);
  }
}

class _FakeScreenShareController extends ScreenShareController {
  _FakeScreenShareController(this.initialState);

  final ScreenShareUiState initialState;
  bool stopped = false;

  @override
  ScreenShareUiState build() => initialState;

  @override
  Future<void> stopSharing() async {
    stopped = true;
    state = ScreenShareUiState.idle();
  }
}

List<SfuParticipantView> _participants(int count) {
  return <SfuParticipantView>[
    for (var i = 0; i < count; i++)
      SfuParticipantView(
        userId: 'u-$i',
        displayName: 'Thành viên $i',
        producerId: 'prod-$i',
        cameraEnabled: true,
        textureId: 100 + i,
        isActiveSpeaker: i == 0,
        trackHealth: i == 1 ? SfuTrackHealth.audioFirst : SfuTrackHealth.normal,
      ),
  ];
}

void main() {
  group('GroupCallPage responsive 4 vs 9 tiles, Active Speaker, Audio-First & Reconnect', () {
    testWidgets('renders 4 tiles/page on Mobile (<720px) and 9 tiles/page on Desktop (>=720px)', (
      tester,
    ) async {
      // Arrange Mobile 390x844
      final mobileCtrl = _FakeGroupCallController(
        GroupCallSessionState(
          callId: 'c-1',
          roomId: 'r-1',
          conversationId: 'conv-1',
          roomTitle: 'Họp Backend GĐ3',
          phase: GroupCallPhase.active,
          participants: _participants(12),
          localControls: const CallMediaControlsState(cameraEnabled: true),
        ),
      );
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      await tester.pumpWidget(
        ProviderScope(
          key: const ValueKey<String>('mobile-scope'),
          overrides: [groupCallControllerProvider.overrideWith(() => mobileCtrl)],
          child: const MaterialApp(home: GroupCallPage(conversationId: 'conv-1')),
        ),
      );
      await tester.pump();

      // Assert Mobile: 4 Texture tiles, page 1 / 3, Active Speaker icon, Audio-First chip on u-1 only
      expect(
        find.byType(Texture),
        findsNWidgets(3),
      ); // 4 tiles total, u-1 is Audio-First (no Texture)
      expect(find.text('1 / 3'), findsOneWidget);
      expect(find.byIcon(Icons.graphic_eq), findsOneWidget);
      expect(find.text(L10nKeys.resolve(L10nKeys.callGroupStreamAudioFirst)), findsOneWidget);

      // Act: Resize to Desktop 1280x800
      final desktopCtrl = _FakeGroupCallController(
        GroupCallSessionState(
          callId: 'c-1',
          roomId: 'r-1',
          conversationId: 'conv-1',
          roomTitle: 'Họp Backend GĐ3',
          phase: GroupCallPhase.active,
          participants: _participants(12),
          viewportProfile: SfuViewportProfile.desktop,
          localControls: const CallMediaControlsState(cameraEnabled: true),
        ),
      );
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      await tester.pumpWidget(
        ProviderScope(
          key: const ValueKey<String>('desktop-scope'),
          overrides: [groupCallControllerProvider.overrideWith(() => desktopCtrl)],
          child: const MaterialApp(home: GroupCallPage(conversationId: 'conv-1')),
        ),
      );
      await tester.pump();

      // Assert Desktop: 9 tiles/page (8 Textures + 1 Audio-First), page 1 / 2, Sidebar visible
      expect(find.byType(Texture), findsNWidgets(8));
      expect(find.text('1 / 2'), findsOneWidget);
      expect(find.text('Thành viên (12)'), findsOneWidget);

      // Act: Keyboard shortcuts M, V, PageDown
      await tester.sendKeyEvent(LogicalKeyboardKey.keyM);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyV);
      await tester.sendKeyEvent(LogicalKeyboardKey.pageDown);
      expect(desktopCtrl.micToggled, isTrue);
      expect(desktopCtrl.camToggled, isTrue);
      expect(desktopCtrl.lastPage, 1);
    });

    testWidgets(
      'renders RECONNECT_MEDIA banner without closing and ROOM_CAPACITY_REACHED error card',
      (tester) async {
        // Arrange RECONNECT_MEDIA
        final reconnectCtrl = _FakeGroupCallController(
          GroupCallSessionState(
            callId: 'c-rec',
            roomId: 'r-rec',
            conversationId: 'conv-rec',
            roomTitle: 'Họp SFU',
            phase: GroupCallPhase.reconnectingMedia,
            participants: _participants(3),
            localControls: const CallMediaControlsState(),
          ),
        );
        await tester.pumpWidget(
          ProviderScope(
            key: const ValueKey<String>('reconnect-scope'),
            overrides: [groupCallControllerProvider.overrideWith(() => reconnectCtrl)],
            child: const MaterialApp(home: GroupCallPage(conversationId: 'conv-rec')),
          ),
        );
        await tester.pump();

        expect(find.text(L10nKeys.resolve(L10nKeys.callGroupSfuReconnecting)), findsOneWidget);
        expect(find.byType(GroupCallPage), findsOneWidget);

        // Arrange ROOM_CAPACITY_REACHED
        final fullCtrl = _FakeGroupCallController(
          GroupCallSessionState(
            callId: 'c-full',
            roomId: 'r-full',
            conversationId: 'conv-full',
            roomTitle: 'Phòng đầy',
            phase: GroupCallPhase.ended,
            errorMessage: L10nKeys.resolve(L10nKeys.errorRoomCapacityReached),
            localControls: const CallMediaControlsState(),
          ),
        );
        await tester.pumpWidget(
          ProviderScope(
            key: const ValueKey<String>('capacity-scope'),
            overrides: [groupCallControllerProvider.overrideWith(() => fullCtrl)],
            child: const MaterialApp(home: GroupCallPage(conversationId: 'conv-full')),
          ),
        );
        await tester.pump();

        expect(find.text(L10nKeys.resolve(L10nKeys.callGroupCapacityTitle)), findsOneWidget);
        expect(find.text(L10nKeys.resolve(L10nKeys.errorRoomCapacityReached)), findsOneWidget);
      },
    );
  });

  group('ScreenShare dialogs, Stage, InviteSheet & safe stage closure', () {
    testWidgets('MacosTccPreflightDialog shows Open System Settings & Restart buttons', (
      tester,
    ) async {
      // Arrange
      var opened = false;
      var restarted = false;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: MacosTccPreflightDialog(
              onOpenSystemSettings: () => opened = true,
              onRestartApp: () => restarted = true,
            ),
          ),
        ),
      );

      // Act & Assert
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.screenShareMacosTccOpenSettings)));
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.screenShareMacosTccRestartApp)));
      expect(opened, isTrue);
      expect(restarted, isTrue);
    });

    testWidgets(
      'LinuxPortalErrorDialog renders install command and ScreenShareSourceDialog shows DPI %',
      (tester) async {
        // Arrange
        await tester.pumpWidget(
          const MaterialApp(
            home: Scaffold(
              body: LinuxPortalErrorDialog(
                missingPackages: <String>['pipewire', 'xdg-desktop-portal'],
              ),
            ),
          ),
        );
        expect(
          find.text(L10nKeys.resolve(L10nKeys.screenShareLinuxPortalMissingTitle)),
          findsOneWidget,
        );
        expect(find.textContaining('sudo apt install pipewire xdg-desktop-portal'), findsOneWidget);

        ScreenShareSourceInfo? picked;
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: ScreenShareSourceDialog(
                sources: const <ScreenShareSourceInfo>[
                  ScreenShareSourceInfo(
                    sourceId: 'disp-1',
                    title: 'Màn hình 1',
                    isWindow: false,
                    width: 2560,
                    height: 1440,
                    dpiScalePercent: 150,
                  ),
                ],
                onRefresh: () {},
                onStartShare: (src) => picked = src,
              ),
            ),
          ),
        );
        expect(find.text('150% DPI'), findsOneWidget);
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.screenShareActionStart)));
        await tester.pumpAndSettle();
        expect(picked?.sourceId, 'disp-1');
      },
    );

    testWidgets(
      'ScreenShareStage renders InteractiveViewer + Texture & InviteThirdPartySheet caps at 16',
      (tester) async {
        // Arrange
        final shareCtrl = _FakeScreenShareController(ScreenShareUiState.idle());
        final callCtrl = _FakeGroupCallController(
          GroupCallSessionState(
            callId: 'c-share',
            roomId: 'r-share',
            conversationId: 'conv-share',
            roomTitle: 'Screen Share Test',
            phase: GroupCallPhase.active,
            participants: _participants(3),
            localControls: const CallMediaControlsState(screenShareActive: true),
            activeScreenShare: const ActiveScreenShareView(
              sharerUserId: 'u-0',
              sharerDisplayName: 'Minh',
              sourceId: 'win-code',
              sourceTitle: 'VS Code',
              dpiScalePercent: 150,
              textureId: 505,
              isLocal: true,
            ),
          ),
        );
        await tester.pumpWidget(
          ProviderScope(
            overrides: [
              groupCallControllerProvider.overrideWith(() => callCtrl),
              screenShareControllerProvider.overrideWith(() => shareCtrl),
            ],
            child: const MaterialApp(home: GroupCallPage(conversationId: 'conv-share')),
          ),
        );
        await tester.pump();

        expect(find.byType(ScreenShareStage), findsOneWidget);
        expect(find.byType(InteractiveViewer), findsOneWidget);
        expect(find.textContaining('150% DPI'), findsOneWidget);

        // Invite sheet test
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: InviteThirdPartySheet(
                currentParticipantCount: 15,
                candidates: const <InviteCandidateItem>[
                  InviteCandidateItem(userId: 'u-a', displayName: 'An', username: 'an'),
                  InviteCandidateItem(userId: 'u-b', displayName: 'Bình', username: 'binh'),
                ],
                onConfirmInvite: (_) {},
              ),
            ),
          ),
        );
        expect(find.text(L10nKeys.resolve(L10nKeys.callGroupInviteKeepP2pNote)), findsOneWidget);
        expect(find.text('0 / 1  •  15/16'), findsOneWidget);
      },
    );

    testWidgets('navigates to AppRoutes.home on back-to-chat when GoRouter cannot pop', (
      tester,
    ) async {
      // Arrange
      final endedCtrl = _FakeGroupCallController(
        GroupCallSessionState(
          callId: 'c-ended',
          roomId: 'r-ended',
          conversationId: 'conv-ended',
          roomTitle: 'Phòng đầy',
          phase: GroupCallPhase.ended,
          errorMessage: L10nKeys.resolve(L10nKeys.errorRoomCapacityReached),
          localControls: const CallMediaControlsState(),
        ),
      );
      final router = GoRouter(
        initialLocation: '/calls/r-ended?group=1',
        routes: <RouteBase>[
          GoRoute(
            path: AppRoutes.home,
            builder: (_, __) => const Scaffold(body: Text('GROUP_HOME_FALLBACK')),
          ),
          GoRoute(
            path: AppRoutes.call,
            builder: (_, __) => const GroupCallPage(conversationId: 'conv-ended'),
          ),
        ],
      );
      addTearDown(router.dispose);

      await tester.pumpWidget(
        ProviderScope(
          overrides: [groupCallControllerProvider.overrideWith(() => endedCtrl)],
          child: MaterialApp.router(routerConfig: router),
        ),
      );
      await tester.pumpAndSettle();

      // Act
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callGroupCapacityBackToChat)));
      await tester.pumpAndSettle();

      // Assert
      expect(find.text('GROUP_HOME_FALLBACK'), findsOneWidget);
    });

    testWidgets(
      'displays live call duration and minimizes via AppBar button or Escape without leaving',
      (tester) async {
        // Arrange
        final connectedAt = DateTime.now().millisecondsSinceEpoch - 65000;
        final activeCtrl = _FakeGroupCallController(
          GroupCallSessionState(
            callId: 'c-min',
            roomId: 'r-min',
            conversationId: 'conv-min',
            roomTitle: 'Họp Sprint 4',
            phase: GroupCallPhase.active,
            connectedAtMs: connectedAt,
            participants: _participants(3),
            localControls: const CallMediaControlsState(cameraEnabled: true),
          ),
        );
        final router = GoRouter(
          initialLocation: AppRoutes.home,
          routes: <RouteBase>[
            GoRoute(
              path: AppRoutes.home,
              builder: (context, __) => Scaffold(
                body: ElevatedButton(
                  onPressed: () => context.push(AppRoutes.callPath('r-min', isGroup: true)),
                  child: const Text('OPEN_GROUP_CALL'),
                ),
              ),
            ),
            GoRoute(
              path: AppRoutes.call,
              builder: (_, __) => const GroupCallPage(conversationId: 'conv-min'),
            ),
          ],
        );
        addTearDown(router.dispose);

        await tester.pumpWidget(
          ProviderScope(
            overrides: [groupCallControllerProvider.overrideWith(() => activeCtrl)],
            child: MaterialApp.router(routerConfig: router),
          ),
        );
        await tester.pumpAndSettle();

        // Act 1: navigate into group call and verify duration + minimize button
        await tester.tap(find.text('OPEN_GROUP_CALL'));
        await tester.pumpAndSettle();
        expect(find.byType(GroupCallPage), findsOneWidget);
        expect(find.text('01:05'), findsOneWidget);

        await tester.pump(const Duration(seconds: 2));
        expect(find.text('01:07'), findsOneWidget);

        await tester.tap(find.byIcon(Icons.keyboard_arrow_down_rounded));
        await tester.pumpAndSettle();
        expect(find.text('OPEN_GROUP_CALL'), findsOneWidget);
        expect(activeCtrl.leftCall, isFalse);

        // Act 2: reopen group call and press Escape
        await tester.tap(find.text('OPEN_GROUP_CALL'));
        await tester.pumpAndSettle();
        await tester.sendKeyEvent(LogicalKeyboardKey.escape);
        await tester.pumpAndSettle();

        // Assert 2: minimized without calling leaveCall
        expect(find.text('OPEN_GROUP_CALL'), findsOneWidget);
        expect(activeCtrl.leftCall, isFalse);
      },
    );

    testWidgets(
      'Wave 5: unifies dark callStageSurface, AppCallControlDock, AppAvatar & AppNoticeBanner',
      (tester) async {
        tester.view.physicalSize = const Size(1280, 800);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final activeCtrl = _FakeGroupCallController(
          const GroupCallSessionState(
            callId: 'c-w5',
            roomId: 'r-w5',
            conversationId: 'conv-w5',
            roomTitle: 'Họp Wave 5',
            phase: GroupCallPhase.active,
            bannerNoticeKey: L10nKeys.callGroupUpgradeFallbackP2p,
            participants: <SfuParticipantView>[
              SfuParticipantView(userId: 'u-1', displayName: 'Minh Anh', isLocal: true),
              SfuParticipantView(userId: 'u-2', displayName: 'Lan Phương'),
            ],
            viewportProfile: SfuViewportProfile.desktop,
            localControls: CallMediaControlsState(),
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: [groupCallControllerProvider.overrideWith(() => activeCtrl)],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: const GroupCallPage(conversationId: 'conv-w5'),
            ),
          ),
        );
        await tester.pump();

        final scaffold = tester.widget<Scaffold>(find.byType(Scaffold));
        expect(scaffold.backgroundColor, AppSemanticColors.light.callStageSurface);
        expect(find.byType(AppCallControlDock), findsOneWidget);
        expect(find.byType(AppCallActionButton), findsNWidgets(7));
        expect(find.byType(AppAvatar), findsNWidgets(2));
        expect(find.byIcon(Icons.person), findsNothing);
        expect(find.byType(MaterialBanner), findsNothing);
        expect(find.byType(AppNoticeBanner), findsOneWidget);

        // Verify dark empty waiting and capacity views use AppEmptyState / AppErrorState
        final waitingCtrl = _FakeGroupCallController(
          const GroupCallSessionState(
            callId: 'c-wait',
            roomId: 'r-wait',
            conversationId: 'conv-wait',
            roomTitle: 'Phòng chờ',
            phase: GroupCallPhase.active,
            emptyRoomCountdownSecs: 45,
            participants: <SfuParticipantView>[
              SfuParticipantView(userId: 'u-1', displayName: 'Minh Anh', isLocal: true),
            ],
            localControls: CallMediaControlsState(),
          ),
        );
        await tester.pumpWidget(
          ProviderScope(
            key: const ValueKey<String>('w5-waiting-scope'),
            overrides: [groupCallControllerProvider.overrideWith(() => waitingCtrl)],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: const GroupCallPage(conversationId: 'conv-wait'),
            ),
          ),
        );
        await tester.pump();

        final emptyState = tester.widget<AppEmptyState>(find.byType(AppEmptyState));
        expect(emptyState.onDarkStage, isTrue);
        expect(find.text('45s'), findsOneWidget);

        // Verify dark capacity error view uses AppErrorState(onDarkStage: true)
        final errorCtrl = _FakeGroupCallController(
          GroupCallSessionState(
            callId: 'c-err',
            roomId: 'r-err',
            conversationId: 'conv-err',
            roomTitle: 'Phòng đầy',
            phase: GroupCallPhase.ended,
            errorMessage: L10nKeys.resolve(L10nKeys.errorRoomCapacityReached),
            localControls: const CallMediaControlsState(),
          ),
        );
        await tester.pumpWidget(
          ProviderScope(
            key: const ValueKey<String>('w5-error-scope'),
            overrides: [groupCallControllerProvider.overrideWith(() => errorCtrl)],
            child: MaterialApp(
              theme: AppTheme.light(),
              home: const GroupCallPage(conversationId: 'conv-err'),
            ),
          ),
        );
        await tester.pump();
        final errorState = tester.widget<AppErrorState>(find.byType(AppErrorState));
        expect(errorState.onDarkStage, isTrue);

        // Verify InviteThirdPartySheet uses AppSearchField
        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light(),
            home: Scaffold(
              body: InviteThirdPartySheet(
                candidates: const <InviteCandidateItem>[
                  InviteCandidateItem(userId: 'u-a', displayName: 'An', username: 'an'),
                ],
                onConfirmInvite: (_) {},
              ),
            ),
          ),
        );
        expect(find.byType(AppSearchField), findsOneWidget);
      },
    );
  });
}
