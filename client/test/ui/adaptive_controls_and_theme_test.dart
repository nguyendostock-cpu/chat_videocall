import 'dart:async';

import 'package:chat_client/pages/contacts/contacts_page.dart';
import 'package:chat_client/pages/settings/settings_page.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/contacts/contact_search_card.dart';
import 'package:flutter/cupertino.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

void main() {
  group('Theme, Semantic Colors & Breakpoints', () {
    test('should attach AppSemanticColors and Vietnamese TextTheme metrics in Light/Dark', () {
      final light = AppTheme.light();
      final dark = AppTheme.dark();

      final lightExt = light.extension<AppSemanticColors>();
      final darkExt = dark.extension<AppSemanticColors>();

      expect(lightExt, isNotNull);
      expect(darkExt, isNotNull);
      expect(lightExt!.activeSpeakerRing, const Color(0xFF22C55E));
      expect(darkExt!.activeSpeakerRing, const Color(0xFF4ADE80));
      expect(light.textTheme.bodyLarge?.height, greaterThanOrEqualTo(1.35));
      expect(light.textTheme.headlineSmall?.height, greaterThanOrEqualTo(1.35));
    });

    test('should classify Compact (<720), Medium (720..1099), Expanded (>=1100)', () {
      expect(AppBreakpoints.fromWidth(390), WindowSizeClass.compact);
      expect(AppBreakpoints.fromWidth(719), WindowSizeClass.compact);
      expect(AppBreakpoints.fromWidth(720), WindowSizeClass.medium);
      expect(AppBreakpoints.fromWidth(900), WindowSizeClass.medium);
      expect(AppBreakpoints.fromWidth(1099), WindowSizeClass.medium);
      expect(AppBreakpoints.fromWidth(1100), WindowSizeClass.expanded);
      expect(AppBreakpoints.fromWidth(1280), WindowSizeClass.expanded);
    });
  });

  group('.adaptive Controls (Cupertino iOS vs Material Android/Desktop)', () {
    late _MockChatCoreSdk sdk;
    late StreamController<CoreEvent> events;

    setUp(() {
      sdk = _MockChatCoreSdk();
      events = StreamController<CoreEvent>.broadcast();
      when(() => sdk.events).thenAnswer((_) => events.stream);
      when(() => sdk.getMyProfile()).thenAnswer(
        (_) async => const UserProfileDto(id: 'u1', username: 'alice', displayName: 'Alice'),
      );
      when(() => sdk.listBlockedUsers()).thenAnswer((_) async => const <BlockedUserDto>[]);
    });

    tearDown(() async {
      await events.close();
    });

    testWidgets('(b1) SettingsPage uses adaptive SwitchListTile on iOS and Android',
        (tester) async {
      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(
            key: const ValueKey<String>('ios-settings'),
            theme: AppTheme.light().copyWith(platform: TargetPlatform.iOS),
            home: const SettingsPage(),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(SwitchListTile), findsNWidgets(2));
      final switches = tester.widgetList<Switch>(find.byType(Switch)).toList();
      expect(switches, hasLength(2));
      expect(switches.first.value, isFalse);
      expect(switches.last.value, isFalse);
      await tester.ensureVisible(find.byType(Switch).first);
      await tester.tap(find.byType(Switch).first);
      await tester.pumpAndSettle();
      expect(tester.widgetList<Switch>(find.byType(Switch)).first.value, isTrue);

      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(
            key: const ValueKey<String>('android-settings'),
            theme: AppTheme.light().copyWith(platform: TargetPlatform.android),
            home: const SettingsPage(),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(SwitchListTile), findsNWidgets(2));
      expect(find.byType(Switch), findsNWidgets(2));
    });

    testWidgets('(b2) AdaptiveLoadingIndicator & showAdaptiveConfirmDialog adapt to iOS vs Android',
        (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          key: const ValueKey<String>('ios-adaptive'),
          theme: AppTheme.light().copyWith(platform: TargetPlatform.iOS),
          home: Builder(
            builder: (context) => Scaffold(
              body: Column(
                children: <Widget>[
                  const AdaptiveLoadingIndicator(),
                  ElevatedButton(
                    onPressed: () {
                      unawaited(
                        showAdaptiveConfirmDialog(
                          context: context,
                          title: 'Rời nhóm',
                          message: 'Xác nhận rời nhóm?',
                          confirmLabel: 'Rời nhóm',
                          isDestructive: true,
                        ),
                      );
                    },
                    child: const Text('Mở dialog'),
                  ),
                ],
              ),
            ),
          ),
        ),
      );

      expect(find.byType(CupertinoActivityIndicator), findsOneWidget);
      await tester.tap(find.text('Mở dialog'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect(find.byType(CupertinoAlertDialog), findsOneWidget);
      expect(find.byType(CupertinoDialogAction), findsNWidgets(2));
      await tester.tap(find.text('Hủy'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));

      // Switch to Android Material 3.
      await tester.pumpWidget(
        MaterialApp(
          key: const ValueKey<String>('android-adaptive'),
          theme: AppTheme.light().copyWith(platform: TargetPlatform.android),
          home: Builder(
            builder: (context) => Scaffold(
              body: Column(
                children: <Widget>[
                  const AdaptiveLoadingIndicator(),
                  ElevatedButton(
                    onPressed: () {
                      unawaited(
                        showAdaptiveConfirmDialog(
                          context: context,
                          title: 'Rời nhóm',
                          message: 'Xác nhận rời nhóm?',
                          confirmLabel: 'Rời nhóm',
                          isDestructive: true,
                        ),
                      );
                    },
                    child: const Text('Mở dialog'),
                  ),
                ],
              ),
            ),
          ),
        ),
      );

      expect(find.byType(CupertinoActivityIndicator), findsNothing);
      expect(find.byType(CircularProgressIndicator), findsOneWidget);
      await tester.tap(find.text('Mở dialog'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect(find.byType(CupertinoAlertDialog), findsNothing);
      expect(find.byType(Dialog), findsOneWidget);
      expect(find.text('Xác nhận rời nhóm?'), findsOneWidget);
      expect(find.widgetWithText(FilledButton, 'Rời nhóm'), findsOneWidget);
    });

    testWidgets('(b3) ContactsPage & SettingsPage render cleanly at 390x844 and 1280x800',
        (tester) async {
      for (final size in const <Size>[Size(390, 844), Size(1280, 800)]) {
        tester.view.physicalSize = size;
        tester.view.devicePixelRatio = 1.0;

        await tester.pumpWidget(
          ProviderScope(
            overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
            child: MaterialApp(theme: AppTheme.light(), home: const ContactsPage()),
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        await tester.pumpWidget(
          ProviderScope(
            overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
            child: MaterialApp(theme: AppTheme.light(), home: const SettingsPage()),
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      }

      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });

    testWidgets(
      '(b4) ContactsPage at 390x844 keeps 0 overflow, >=48dp hit targets, and compact menu',
      (tester) async {
        when(() => sdk.searchUsers('minh')).thenAnswer(
          (_) async => const <UserProfileDto>[
            UserProfileDto(
              id: 'u-minh',
              username: 'minh',
              displayName: 'Minh Kỹ Sư Hệ Thống Rất Dài',
            ),
          ],
        );

        tester.view.physicalSize = const Size(390, 844);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.reset);

        await tester.pumpWidget(
          ProviderScope(
            overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
            child: MaterialApp(theme: AppTheme.light(), home: const ContactsPage()),
          ),
        );
        await tester.pumpAndSettle();

        await tester.enterText(find.byType(TextField).first, 'minh');
        await tester.tap(find.byTooltip('Tìm người dùng'));
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);
        expect(
          find.descendant(of: find.byType(ContactSearchCard), matching: find.byIcon(Icons.block)),
          findsNothing,
        );
        expect(
          find.descendant(
            of: find.byType(ContactSearchCard),
            matching: find.byIcon(Icons.flag_outlined),
          ),
          findsNothing,
        );

        for (final icon in const <IconData>[
          Icons.call_outlined,
          Icons.videocam_outlined,
          Icons.chat_bubble_outline,
          Icons.more_vert,
        ]) {
          final button = find.ancestor(
            of: find.byIcon(icon),
            matching: find.byType(IconButton),
          );
          expect(button, findsOneWidget);
          final size = tester.getSize(button);
          expect(size.width, greaterThanOrEqualTo(48.0));
          expect(size.height, greaterThanOrEqualTo(48.0));
        }

        await tester.tap(find.byIcon(Icons.more_vert));
        await tester.pumpAndSettle();
        expect(find.text('Chặn người dùng'), findsOneWidget);
        expect(find.text('Báo cáo vi phạm'), findsOneWidget);

        await tester.tapAt(Offset.zero);
        await tester.pumpAndSettle();

        tester.view.physicalSize = const Size(800, 600);
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(find.byIcon(Icons.more_vert), findsNothing);
        for (final icon in const <IconData>[
          Icons.call_outlined,
          Icons.videocam_outlined,
          Icons.chat_bubble_outline,
          Icons.block,
          Icons.flag_outlined,
        ]) {
          expect(
            find.descendant(of: find.byType(ContactSearchCard), matching: find.byIcon(icon)),
            findsOneWidget,
          );
        }
      },
    );
  });
}
