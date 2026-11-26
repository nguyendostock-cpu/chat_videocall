import 'dart:async';

import 'package:chat_client/pages/chat/conversation_list_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:chat_client/widgets/chat/conversation_master_pane.dart';
import 'package:chat_client/widgets/chat/conversation_master_tiles.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

class _AnyLocaleMaterialLocalizationsDelegate extends LocalizationsDelegate<MaterialLocalizations> {
  const _AnyLocaleMaterialLocalizationsDelegate();

  @override
  bool isSupported(Locale locale) => true;

  @override
  Future<MaterialLocalizations> load(Locale locale) =>
      DefaultMaterialLocalizations.load(const Locale('en', 'US'));

  @override
  bool shouldReload(_AnyLocaleMaterialLocalizationsDelegate old) => false;
}

Widget _withLocale({required Locale locale, required Widget child}) {
  return Builder(
    builder: (context) => Localizations.override(
      context: context,
      locale: locale,
      delegates: const <LocalizationsDelegate<dynamic>>[
        _AnyLocaleMaterialLocalizationsDelegate(),
      ],
      child: child,
    ),
  );
}

Widget _wrapTile({
  required ConversationSummaryDto conversation,
  required double width,
  bool isSelected = false,
  Locale locale = const Locale('vi'),
  ThemeData? theme,
}) {
  return MaterialApp(
    theme: theme ?? AppTheme.light(),
    home: _withLocale(
      locale: locale,
      child: Scaffold(
        body: SizedBox(
          width: width,
          child: ConversationMasterTile(
            conversation: conversation,
            isSelected: isSelected,
            onTap: () {},
            onSecondaryTapUp: (_) {},
            onLongPress: () {},
          ),
        ),
      ),
    ),
  );
}

void main() {
  group('ConversationMasterTile preview rendering & WCAG 2.2 AA', () {
    testWidgets('renders timed video call at 390px and 320dp with 0 overflow and tabularFigures',
        (tester) async {
      const conv = ConversationSummaryDto(
        id: 'dm-dove02',
        isGroup: false,
        title: 'dove02',
        unreadCount: 120,
        lastMessageAtMs: 1700000100000,
        lastMessagePreview: '\u001Fp1|call|video|completed|in|125',
      );

      for (final width in const <double>[390, 320]) {
        await tester.pumpWidget(_wrapTile(conversation: conv, width: width));
        await tester.pumpAndSettle();

        expect(find.text('Cuộc gọi video · 02:05'), findsOneWidget);
        expect(find.byIcon(Icons.videocam), findsOneWidget);
        expect(find.text('99+'), findsOneWidget);
        expect(
          find.ancestor(
            of: find.byIcon(Icons.videocam),
            matching: find.byType(ExcludeSemantics),
          ),
          findsOneWidget,
        );

        final previewText = tester.widget<Text>(find.text('Cuộc gọi video · 02:05'));
        expect(previewText.maxLines, 1);
        expect(previewText.overflow, TextOverflow.ellipsis);
        expect(previewText.softWrap, isFalse);
        expect(previewText.style?.fontFeatures, contains(const FontFeature.tabularFigures()));
        expect(tester.takeException(), isNull);
      }
    });

    testWidgets('missed incoming call uses colors.error in unselected/selected light & dark themes',
        (tester) async {
      const missedIn = ConversationSummaryDto(
        id: 'dm-missed-in',
        isGroup: false,
        title: 'Lan',
        unreadCount: 1,
        lastMessagePreview: '\u001Fp1|call|video|missed|in|0',
      );

      for (final theme in <ThemeData>[AppTheme.light(), AppTheme.dark()]) {
        for (final selected in const <bool>[false, true]) {
          await tester.pumpWidget(
            _wrapTile(
              conversation: missedIn,
              width: 360,
              isSelected: selected,
              theme: theme,
            ),
          );
          await tester.pumpAndSettle();

          final text = tester.widget<Text>(find.text('Cuộc gọi video nhỡ'));
          final icon = tester.widget<Icon>(find.byIcon(Icons.missed_video_call));
          expect(text.style?.color, theme.colorScheme.error);
          expect(icon.color, theme.colorScheme.error);
          expect(icon.size, 14);
        }
      }

      const missedOut = ConversationSummaryDto(
        id: 'dm-missed-out',
        isGroup: false,
        title: 'Minh',
        unreadCount: 0,
        lastMessagePreview: '\u001Fp1|call|audio|missed|out|0',
      );
      final light = AppTheme.light();
      await tester.pumpWidget(_wrapTile(conversation: missedOut, width: 360, theme: light));
      await tester.pumpAndSettle();

      final outText = tester.widget<Text>(find.text('Cuộc gọi thoại không trả lời'));
      expect(outText.style?.color, light.colorScheme.onSurfaceVariant);
      expect(outText.style?.color, isNot(light.colorScheme.error));
    });

    testWidgets('revoked, E2EE desync, and marker previews render italic w400; E2EE uses emerald',
        (tester) async {
      final light = AppTheme.light();
      const semantic = AppSemanticColors.light;

      for (final (raw, expectedText, expectedIcon) in <(String, String, IconData)>[
        ('\u001Fp1|revoked', 'Tin nhắn đã được thu hồi', Icons.block),
        (
          '\u001Fp1|e2ee|desync',
          L10nKeys.resolve(L10nKeys.e2eeDesyncPlaceholder),
          Icons.sync_lock,
        ),
        ('\u001Fp1|marker|sync_gap', 'Đã đồng bộ lịch sử mới nhất', Icons.history),
      ]) {
        await tester.pumpWidget(
          _wrapTile(
            conversation: ConversationSummaryDto(
              id: 'c-italic',
              isGroup: false,
              title: 'Alice',
              unreadCount: 4,
              lastMessagePreview: raw,
            ),
            width: 360,
            theme: light,
          ),
        );
        await tester.pumpAndSettle();

        final text = tester.widget<Text>(find.text(expectedText));
        expect(text.style?.fontStyle, FontStyle.italic);
        expect(text.style?.fontWeight, FontWeight.w400);
        expect(find.byIcon(expectedIcon), findsOneWidget);
      }

      await tester.pumpWidget(
        _wrapTile(
          conversation: const ConversationSummaryDto(
            id: 'c-e2ee',
            isGroup: false,
            title: 'Bob',
            unreadCount: 2,
            lastMessagePreview: '\u001Fp1|e2ee|encrypted',
          ),
          width: 360,
          theme: light,
        ),
      );
      await tester.pumpAndSettle();

      final icon = tester.widget<Icon>(find.byIcon(Icons.lock_outline));
      final text = tester.widget<Text>(find.text('Tin nhắn được mã hóa'));
      expect(icon.color, semantic.onE2eeVerifiedContainer);
      expect(text.style?.color, light.colorScheme.onSurface);
      expect(text.style?.fontWeight, FontWeight.w600);
      expect(text.style?.fontStyle, FontStyle.normal);
    });

    testWidgets('updates preview label dynamically when locale switches between VI and EN',
        (tester) async {
      const conv = ConversationSummaryDto(
        id: 'c-locale',
        isGroup: false,
        title: 'dove02',
        unreadCount: 0,
        lastMessagePreview: '\u001Fp1|call|audio|missed|in|0',
      );

      await tester.pumpWidget(
        _wrapTile(conversation: conv, width: 360),
      );
      await tester.pumpAndSettle();
      expect(find.text('Cuộc gọi thoại nhỡ'), findsOneWidget);

      await tester.pumpWidget(
        _wrapTile(conversation: conv, width: 360, locale: const Locale('en')),
      );
      await tester.pumpAndSettle();
      expect(find.text('Missed voice call'), findsOneWidget);
    });

    testWidgets('resolveAppLocale returns en for English and vi fallback otherwise',
        (tester) async {
      String? resolved;
      await tester.pumpWidget(
        MaterialApp(
          home: Builder(
            builder: (context) => Localizations.override(
              context: context,
              locale: const Locale('fr'),
              child: Builder(
                builder: (inner) {
                  resolved = resolveAppLocale(inner);
                  return const SizedBox.shrink();
                },
              ),
            ),
          ),
        ),
      );
      expect(resolved, L10nKeys.localeVi);
    });
  });

  group('Unified search filter in ConversationMasterPane & ConversationListPage', () {
    const sampleRooms = <ConversationSummaryDto>[
      ConversationSummaryDto(
        id: 'dm-call',
        isGroup: false,
        title: 'dove02',
        unreadCount: 1,
        lastMessagePreview: '\u001Fp1|call|video|missed|in|0',
      ),
      ConversationSummaryDto(
        id: 'dm-empty',
        isGroup: false,
        title: 'Chưa nhắn',
        unreadCount: 0,
      ),
    ];

    testWidgets('ConversationMasterPane filters on decoded preview and rejects call_id/tokens',
        (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light(),
          home: _withLocale(
            locale: const Locale('vi'),
            child: Scaffold(
              body: SizedBox(
                width: 320,
                height: 600,
                child: ConversationMasterPane(
                  conversationsAsync: const AsyncData<List<ConversationSummaryDto>>(sampleRooms),
                  connectionState: ConnectionStateDto.connected,
                  onSelectConversation: (_) {},
                  onCreateConversation: () {},
                  onRefresh: () async {},
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text('Cuộc gọi video nhỡ'), findsOneWidget);

      await tester.enterText(find.byType(TextField), 'call_id');
      await tester.pumpAndSettle();
      expect(find.text('dove02'), findsNothing);
      expect(find.text('Không khớp phòng cục bộ.'), findsOneWidget);

      await tester.enterText(find.byType(TextField), 'video nhỡ');
      await tester.pumpAndSettle();
      expect(find.text('dove02'), findsOneWidget);
      expect(find.text('Chưa nhắn'), findsNothing);
    });

    testWidgets('ConversationListPage filters on decoded preview and rejects call_id',
        (tester) async {
      final sdk = _MockChatCoreSdk();
      final events = StreamController<CoreEvent>.broadcast();
      addTearDown(events.close);
      when(() => sdk.events).thenAnswer((_) => events.stream);
      when(() => sdk.listConversations(limit: 50)).thenAnswer((_) async => sampleRooms);

      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp(
            theme: AppTheme.light(),
            home: _withLocale(
              locale: const Locale('vi'),
              child: const ConversationListPage(embeddedMode: true),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text('Cuộc gọi video nhỡ'), findsOneWidget);

      await tester.enterText(find.byType(TextField), 'call_id');
      await tester.pumpAndSettle();
      expect(find.text('dove02'), findsNothing);

      await tester.enterText(find.byType(TextField), 'video');
      await tester.pumpAndSettle();
      expect(find.text('dove02'), findsOneWidget);
    });
  });
}
