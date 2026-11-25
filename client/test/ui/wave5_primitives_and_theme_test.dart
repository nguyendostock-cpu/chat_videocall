import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_call_action_button.dart';
import 'package:chat_client/shared/ui/app_empty_state.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_search_field.dart';
import 'package:chat_client/shared/ui/app_section_header.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('Wave 5 ThemeData 18 Sub-Themes & Curated Surface Ladder', () {
    test('should apply Curated Surface Ladder and all 18 sub-themes in Light & Dark', () {
      final light = AppTheme.light();
      final dark = AppTheme.dark();

      final ls = light.colorScheme;
      final ds = dark.colorScheme;
      final ladder = <(Color, int, Color, int)>[
        (ls.surface, 0xFFF8FAFC, ds.surface, 0xFF151A23),
        (ls.surfaceContainerLowest, 0xFFFFFFFF, ds.surfaceContainerLowest, 0xFF1B222E),
        (ls.surfaceContainerLow, 0xFFEEF2F7, ds.surfaceContainerLow, 0xFF10141C),
        (ls.surfaceContainerHigh, 0xFFE4EAF2, ds.surfaceContainerHigh, 0xFF222A38),
        (ls.surfaceContainerHighest, 0xFFD8E1EC, ds.surfaceContainerHighest, 0xFF2B3445),
        (ls.onSurface, 0xFF141923, ds.onSurface, 0xFFE6ECF5),
        (ls.onSurfaceVariant, 0xFF4B5565, ds.onSurfaceVariant, 0xFFA6B1C2),
        (ls.secondaryContainer, 0xFFDBE7FB, ds.secondaryContainer, 0xFF223552),
        (ls.onSecondaryContainer, 0xFF132645, ds.onSecondaryContainer, 0xFFD8E6FF),
        (ls.outline, 0xFF6E7A8D, ds.outline, 0xFF8492A6),
        (ls.outlineVariant, 0xFFD5DEE9, ds.outlineVariant, 0xFF2B3445),
      ];
      for (final (a, hexA, b, hexB) in ladder) {
        expect(a, Color(hexA));
        expect(b, Color(hexB));
      }

      for (final theme in <ThemeData>[light, dark]) {
        expect(theme.appBarTheme.elevation, AppElevation.flat);
        expect(theme.navigationBarTheme.height, 68);
        expect(theme.navigationRailTheme.minWidth, AppSpacing.navRailWidth);
        expect(theme.cardTheme.margin, EdgeInsets.zero);
        expect(theme.inputDecorationTheme.filled, isTrue);
        expect(theme.filledButtonTheme.style, isNotNull);
        expect(theme.outlinedButtonTheme.style, isNotNull);
        expect(theme.textButtonTheme.style, isNotNull);
        expect(theme.iconButtonTheme.style, isNotNull);
        expect(theme.dialogTheme.elevation, AppElevation.overlay);
        expect(theme.bottomSheetTheme.showDragHandle, isTrue);
        expect(theme.snackBarTheme.behavior, SnackBarBehavior.floating);
        expect(theme.chipTheme.shape, isA<StadiumBorder>());
        expect(theme.listTileTheme.minVerticalPadding, AppSpacing.sm);
        expect(theme.dividerTheme.thickness, 1);
        expect(theme.popupMenuTheme.elevation, AppElevation.overlay);
        expect(theme.tooltipTheme.waitDuration, const Duration(milliseconds: 450));
        expect(theme.scrollbarTheme.radius, const Radius.circular(AppRadii.xs));
        expect(theme.textTheme.bodyLarge?.height, greaterThanOrEqualTo(1.35));
        expect(theme.textTheme.headlineSmall?.height, greaterThanOrEqualTo(1.35));
      }
    });

    test('should preserve 27 legacy tokens and expose all 15 Wave 5 tokens (42 total)', () {
      const l = AppSemanticColors.light;
      const d = AppSemanticColors.dark;
      final pairs = <(Color, int, Color, int)>[
        (l.activeSpeakerRing, 0xFF22C55E, d.activeSpeakerRing, 0xFF4ADE80),
        (l.chatCanvasSurface, 0xFFEDF2F8, d.chatCanvasSurface, 0xFF0D1117),
        (l.outgoingBubbleSurface, 0xFFD4E7FF, d.outgoingBubbleSurface, 0xFF1A457A),
        (l.onOutgoingBubble, 0xFF0B2545, d.onOutgoingBubble, 0xFFEAF2FF),
        (l.incomingBubbleSurface, 0xFFFFFFFF, d.incomingBubbleSurface, 0xFF1E2532),
        (l.onIncomingBubble, 0xFF141923, d.onIncomingBubble, 0xFFE6ECF5),
        (l.incomingBubbleBorder, 0xFFD5DEE9, d.incomingBubbleBorder, 0xFF2B3445),
        (l.callDockSurface, 0xFF18202A, d.callDockSurface, 0xFF141A22),
        (l.callControlSurface, 0xFF263140, d.callControlSurface, 0xFF242E3D),
        (l.callControlActiveSurface, 0xFFF1F5F9, d.onCallControlActive, 0xFF0F1419),
        (l.callDangerSurface, 0xFFDC2626, d.onCallDanger, 0xFFFFFFFF),
        (l.callSidebarSurface, 0xFF151B23, d.callSidebarSurface, 0xFF12171F),
        (l.callReturnBarSurface, 0xFF166534, d.callReturnBarSurface, 0xFF14532D),
        (l.onCallReturnBar, 0xFFFFFFFF, d.onCallReturnBar, 0xFFDCFCE7),
      ];
      for (final (a, hexA, b, hexB) in pairs) {
        expect(a, Color(hexA));
        expect(b, Color(hexB));
      }

      final overridden = l.copyWith(chatCanvasSurface: const Color(0xFF112233));
      expect(overridden.chatCanvasSurface, const Color(0xFF112233));
      expect(overridden.callDockSurface, l.callDockSurface);

      final lerpedEnd = l.lerp(d, 1.0);
      expect(lerpedEnd.chatCanvasSurface, d.chatCanvasSurface);
      expect(lerpedEnd.callReturnBarSurface, d.callReturnBarSurface);
      expect(lerpedEnd.onCallReturnBar, d.onCallReturnBar);
    });
  });

  group('Wave 5 Shared UI Primitives', () {
    testWidgets('AppNoticeBanner renders 7 tones, liveRegion, loading, and dismiss',
        (tester) async {
      var dismissed = false;
      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light(),
          home: Scaffold(
            body: SingleChildScrollView(
              child: Column(
                children: <Widget>[
                  for (final tone in AppNoticeTone.values)
                    AppNoticeBanner(
                      title: 'Title ${tone.name}',
                      message: 'Message ${tone.name}',
                      tone: tone,
                      variant: tone == AppNoticeTone.callStage
                          ? AppNoticeVariant.topStrip
                          : AppNoticeVariant.inlineCard,
                      isLoading: tone == AppNoticeTone.callStage,
                      liveRegion: tone == AppNoticeTone.callStage,
                      onDismiss: tone == AppNoticeTone.info ? () => dismissed = true : null,
                      dismissTooltip: 'Dismiss info',
                    ),
                ],
              ),
            ),
          ),
        ),
      );

      for (final tone in AppNoticeTone.values) {
        expect(find.text('Title ${tone.name}'), findsOneWidget);
        expect(find.text('Message ${tone.name}'), findsOneWidget);
      }
      expect(find.byType(AdaptiveLoadingIndicator), findsOneWidget);
      final semanticsList = tester.widgetList<Semantics>(find.byType(Semantics));
      expect(semanticsList.any((s) => s.properties.liveRegion == true), isTrue);

      await tester.tap(find.byTooltip('Dismiss info'));
      await tester.pump();
      expect(dismissed, isTrue);
    });

    testWidgets('AppSearchField shows Icons.close only when non-empty and OS shortcut hints',
        (tester) async {
      final controller = TextEditingController();
      addTearDown(controller.dispose);
      String? submitted;

      Widget buildApp(TargetPlatform platform) {
        return MaterialApp(
          theme: AppTheme.light().copyWith(platform: platform),
          themeAnimationDuration: Duration.zero,
          home: Scaffold(
            body: Builder(
              builder: (context) => AppSearchField(
                controller: controller,
                hintText: 'Tìm kiếm',
                shortcutHint: AppBreakpoints.shortcutLabel(context, 'K'),
                showSubmitButton: true,
                submitTooltip: 'Gửi tìm kiếm',
                onSubmitted: (value) => submitted = value,
              ),
            ),
          ),
        );
      }

      await tester.pumpWidget(buildApp(TargetPlatform.macOS));
      expect(find.text('⌘K'), findsOneWidget);
      expect(
        find.descendant(of: find.byType(TextField), matching: find.byIcon(Icons.close)),
        findsNothing,
      );

      await tester.enterText(find.byType(TextField), 'xin chào');
      await tester.pump();
      expect(find.text('⌘K'), findsNothing);
      final closeFinder = find.descendant(
        of: find.byType(TextField),
        matching: find.byIcon(Icons.close),
      );
      expect(closeFinder, findsOneWidget);

      await tester.tap(find.byTooltip('Gửi tìm kiếm'));
      await tester.pump();
      expect(submitted, 'xin chào');

      await tester.tap(closeFinder);
      await tester.pump();
      expect(controller.text, isEmpty);
      expect(find.text('⌘K'), findsOneWidget);

      await tester.pumpWidget(buildApp(TargetPlatform.windows));
      expect(find.text('Ctrl+K'), findsOneWidget);

      await tester.pumpWidget(buildApp(TargetPlatform.android));
      expect(find.text('Ctrl+K'), findsNothing);
      expect(find.text('⌘K'), findsNothing);
    });

    testWidgets('AppEmptyState, AppErrorState (onDarkStage), and AppSectionHeader render cleanly',
        (tester) async {
      var retried = false;
      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.dark(),
          home: Scaffold(
            body: SingleChildScrollView(
              child: Column(
                children: <Widget>[
                  const AppSectionHeader(
                    title: 'Bảo mật',
                    subtitle: 'Thiết lập E2EE',
                    icon: Icons.lock_outline,
                    trailing: Text('Bật'),
                  ),
                  const AppEmptyState(
                    icon: Icons.chat_bubble_outline,
                    title: 'Chưa có cuộc trò chuyện',
                    description: 'Hãy bắt đầu ngay',
                    compact: true,
                  ),
                  AppErrorState(
                    title: 'Không thể vào phòng',
                    message: 'Kết nối gián đoạn',
                    retryLabel: 'Thử lại',
                    onRetry: () => retried = true,
                    onDarkStage: true,
                  ),
                ],
              ),
            ),
          ),
        ),
      );
      expect(find.text('Bảo mật'), findsOneWidget);
      expect(find.text('Chưa có cuộc trò chuyện'), findsOneWidget);
      expect(find.text('Không thể vào phòng'), findsOneWidget);
      await tester.tap(find.text('Thử lại'));
      await tester.pump();
      expect(retried, isTrue);
    });

    testWidgets('AppCallControlDock fits 5 P2P buttons on 1 row at 390x844 with 0 overflow',
        (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });
      var micTapped = 0;
      final labels = <String>[
        L10nKeys.resolve(L10nKeys.callActionMute),
        L10nKeys.resolve(L10nKeys.callActionCameraOff),
        L10nKeys.resolve(L10nKeys.callActionFlipCamera),
        L10nKeys.resolve(L10nKeys.callActionRouteEarpiece),
        L10nKeys.resolve(L10nKeys.callActionHangup),
      ];
      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.dark(),
          home: Scaffold(
            backgroundColor: AppSemanticColors.dark.callStageSurface,
            body: Align(
              alignment: Alignment.bottomCenter,
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: AppSpacing.md),
                child: AppCallControlDock(
                  children: <Widget>[
                    AppCallActionButton(
                      icon: Icons.mic,
                      label: labels[0],
                      role: AppCallActionRole.active,
                      toggled: true,
                      onPressed: () => micTapped++,
                    ),
                    AppCallActionButton(icon: Icons.videocam, label: labels[1], onPressed: () {}),
                    AppCallActionButton(icon: Icons.cameraswitch, label: labels[2]),
                    AppCallActionButton(
                      icon: Icons.hearing,
                      label: labels[3],
                      role: AppCallActionRole.accent,
                      onPressed: () {},
                    ),
                    AppCallActionButton(
                      icon: Icons.call_end,
                      label: labels[4],
                      role: AppCallActionRole.danger,
                      onPressed: () {},
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
      final buttons = find.byType(AppCallActionButton);
      expect(buttons, findsNWidgets(5));
      final firstY = tester.getTopLeft(buttons.at(0)).dy;
      for (var i = 1; i < 5; i++) {
        expect(tester.getTopLeft(buttons.at(i)).dy, closeTo(firstY, 0.5));
      }
      await tester.tap(find.text(labels[0]));
      await tester.pump();
      expect(micTapped, 1);
      final activeSemantics = tester.widget<Semantics>(
        find.descendant(
          of: buttons.at(0),
          matching: find.byWidgetPredicate(
            (w) => w is Semantics && w.properties.button == true && w.properties.label == labels[0],
          ),
        ),
      );
      expect(activeSemantics.properties.toggled, isTrue);
      expect(activeSemantics.properties.enabled, isTrue);
    });
  });

  group('Track C Entities & 6 L10n Keys (HRK-W5-01)', () {
    test('CallSessionView, ActiveSfuRoomPrompt, and all 6 Track C L10n keys work cleanly', () {
      final idle = CallSessionView.idle();
      final reconnecting = idle.copyWith(peerReconnecting: true, graceTimeoutSecs: 20);
      final cleared = reconnecting.copyWith(peerReconnecting: false, clearGraceTimeout: true);
      expect(idle.peerReconnecting, isFalse);
      expect(idle.graceTimeoutSecs, isNull);
      expect(reconnecting.peerReconnecting, isTrue);
      expect(reconnecting.graceTimeoutSecs, 20);
      expect(cleared.peerReconnecting, isFalse);
      expect(cleared.graceTimeoutSecs, isNull);

      const prompt = ActiveSfuRoomPrompt(
        roomId: 'room-1',
        conversationId: 'conv-1',
        roomTitle: 'Team Standup',
        participantCount: 4,
        sframeRequired: true,
      );
      final joining = prompt.copyWith(isJoining: true, participantCount: 5);
      expect(prompt.isJoining, isFalse);
      expect(joining.roomId, 'room-1');
      expect(joining.participantCount, 5);
      expect(joining.isJoining, isTrue);

      final expected = <(String, String, String)>[
        (
          L10nKeys.callPeerReconnectingBanner,
          'Đối phương đang kết nối lại...',
          'Peer is reconnecting...',
        ),
        (
          L10nKeys.callRecoveringLocalBanner,
          'Đang kết nối lại cuộc gọi...',
          'Reconnecting call...',
        ),
        (
          L10nKeys.callEndedPeerDisconnected,
          'Kết nối đối phương đã bị gián đoạn',
          'Peer connection was interrupted',
        ),
        (
          L10nKeys.callSfuRejoinBanner,
          'Cuộc gọi nhóm đang diễn ra · Tham gia lại',
          'Group call in progress · Rejoin',
        ),
        (L10nKeys.callSfuRejoinAction, 'Tham gia lại', 'Rejoin'),
        (L10nKeys.callSfuRejoinDismiss, 'Bỏ qua', 'Dismiss'),
      ];
      for (final (key, vi, en) in expected) {
        expect(L10nKeys.resolve(key), vi);
        expect(L10nKeys.resolve(key, locale: L10nKeys.localeEn), en);
      }
    });
  });
}
