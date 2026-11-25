import 'dart:async';

import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/pages/chat/adaptive_workspace_shell.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/app_search_field.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/chat/conversation_master_pane.dart';
import 'package:chat_client/widgets/chat/group_inspector_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

void _stubSdk(_MockChatCoreSdk sdk, Stream<CoreEvent> events) {
  when(() => sdk.events).thenAnswer((_) => events);
  when(() => sdk.listConversations(limit: 50)).thenAnswer(
    (_) async => const <ConversationSummaryDto>[
      ConversationSummaryDto(
        id: 'g-backend',
        isGroup: true,
        title: 'Nhóm Backend GĐ3',
        unreadCount: 3,
        myRole: MemberRoleDto.owner,
        lastMessagePreview: 'Kiểm tra SFU 16 người',
        lastMessageAtMs: 1700000100,
      ),
      ConversationSummaryDto(
        id: 'dm-lan',
        isGroup: false,
        title: 'Lan PM',
        unreadCount: 0,
        lastMessagePreview: 'Ok chốt kịch bản',
        lastMessageAtMs: 1700000050,
      ),
    ],
  );
  when(
    () => sdk.getMessagesPage(
      conversationId: any(named: 'conversationId'),
      direction: any(named: 'direction'),
      limit: any(named: 'limit'),
      anchorRowId: any(named: 'anchorRowId'),
    ),
  ).thenAnswer(
    (_) async => const <MessageDto>[
      MessageDto(
        localRowId: 1,
        serverMsgId: 'srv-1',
        conversationId: 'g-backend',
        senderId: 'u-minh',
        bodyText: 'Chào cả nhóm!',
        sendStatus: 'SENT',
        createdAtMs: 1700000100,
      ),
      MessageDto(
        localRowId: 2,
        serverMsgId: 'srv-2',
        conversationId: 'g-backend',
        senderId: 'u-me',
        msgType: MessageTypeDto.media,
        mediaId: 'm-1',
        media: MediaMetadataDto(
          mediaId: 'm-1',
          fileName: 'spec_sfu.pdf',
          mimeType: 'application/pdf',
          sizeBytes: 204800,
        ),
        sendStatus: 'SENT',
        createdAtMs: 1700000200,
      ),
    ],
  );
  when(
    () => sdk.markConversationRead(
      conversationId: any(named: 'conversationId'),
      seqId: any(named: 'seqId'),
    ),
  ).thenAnswer((_) async {});
  when(() => sdk.getConversationDetails('g-backend')).thenAnswer(
    (_) async => const ConversationDetailDto(
      summary: ConversationSummaryDto(
        id: 'g-backend',
        isGroup: true,
        title: 'Nhóm Backend GĐ3',
        unreadCount: 3,
        myRole: MemberRoleDto.owner,
      ),
      members: <ConversationMemberDto>[
        ConversationMemberDto(
          userId: 'u-me',
          username: 'me',
          displayName: 'Lan Owner',
          role: MemberRoleDto.owner,
        ),
        ConversationMemberDto(
          userId: 'u-minh',
          username: 'minh',
          displayName: 'Minh Admin',
          role: MemberRoleDto.admin,
        ),
      ],
    ),
  );
}

void main() {
  setUpAll(() {
    registerFallbackValue(PageDirection.before);
  });

  group('AdaptiveWorkspaceShell Breakpoints & Shortcuts (UI-D1)', () {
    late _MockChatCoreSdk sdk;
    late StreamController<CoreEvent> events;

    setUp(() {
      sdk = _MockChatCoreSdk();
      events = StreamController<CoreEvent>.broadcast();
      _stubSdk(sdk, events.stream);
    });

    tearDown(() async {
      await events.close();
    });

    Future<void> mountShell(
      WidgetTester tester, {
      required Size size,
      String? initialConversationId,
      bool initialIsGroup = false,
      VoidCallback? onStartGroupSfuCall,
    }) async {
      tester.view.physicalSize = size;
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      const session = AuthSessionDto(
        user: UserProfileDto(id: 'u-me', username: 'me', displayName: 'Lan Owner'),
        deviceId: 'dev-desktop',
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: [
            chatCoreSdkProvider.overrideWithValue(sdk),
            initialAuthSessionProvider.overrideWithValue(session),
          ],
          child: MaterialApp(
            theme: AppTheme.light(),
            home: AdaptiveWorkspaceShell(
              initialConversationId: initialConversationId,
              initialIsGroup: initialIsGroup,
              onStartGroupSfuCall: onStartGroupSfuCall,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
    }

    testWidgets('(a1) renders Compact 390x844 with unread badge, 0 overflow, and opens group room',
        (tester) async {
      await mountShell(tester, size: const Size(390, 844));

      expect(find.byType(NavigationBar), findsOneWidget);
      expect(find.byType(NavigationRail), findsNothing);
      expect(find.byType(ConversationMasterPane), findsOneWidget);
      expect(find.text('Nhóm Backend GĐ3'), findsOneWidget);
      expect(
        find.descendant(of: find.byType(NavigationBar), matching: find.text('3')),
        findsOneWidget,
      );
      expect(tester.takeException(), isNull);

      await tester.tap(find.text('Nhóm Backend GĐ3'));
      await tester.pumpAndSettle();

      expect(find.byType(ChatRoomPage), findsOneWidget);
      expect(find.byIcon(Icons.video_call), findsOneWidget);
      expect(tester.takeException(), isNull);
    });

    testWidgets('(a2) renders Medium 900x700 2-pane + overlay GroupInspector on info tap & Escape',
        (tester) async {
      await mountShell(
        tester,
        size: const Size(900, 700),
        initialConversationId: 'g-backend',
        initialIsGroup: true,
      );

      expect(find.byType(NavigationRail), findsOneWidget);
      expect(
        find.descendant(of: find.byType(NavigationRail), matching: find.text('3')),
        findsOneWidget,
      );
      expect(find.byType(ConversationMasterPane), findsOneWidget);
      expect(find.byType(ChatRoomPage), findsOneWidget);
      expect(find.text('Họp nhóm SFU'), findsOneWidget);
      expect(tester.takeException(), isNull);

      // Escape closes inspector when open, info_outline toggles it back as overlay.
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();
      expect(find.byType(GroupInspectorPanel), findsNothing);

      await tester.tap(find.byIcon(Icons.info_outline));
      await tester.pumpAndSettle();
      expect(find.byType(GroupInspectorPanel), findsOneWidget);
      expect(
        find.descendant(
          of: find.byType(GroupInspectorPanel),
          matching: find.text('spec_sfu.pdf'),
        ),
        findsOneWidget,
      );
      expect(tester.takeException(), isNull);
    });

    testWidgets('(a3) renders Expanded 1280x800 3-pane inline GroupInspector with 0 overflow',
        (tester) async {
      await mountShell(
        tester,
        size: const Size(1280, 800),
        initialConversationId: 'g-backend',
        initialIsGroup: true,
      );

      expect(find.byType(NavigationRail), findsOneWidget);
      expect(find.byType(ConversationMasterPane), findsOneWidget);
      expect(find.byType(ChatRoomPage), findsOneWidget);
      expect(find.byType(GroupInspectorPanel), findsOneWidget);
      expect(
        find.descendant(
          of: find.byType(GroupInspectorPanel),
          matching: find.text('Minh Admin'),
        ),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: find.byType(GroupInspectorPanel),
          matching: find.text('spec_sfu.pdf'),
        ),
        findsOneWidget,
      );
      expect(tester.takeException(), isNull);
    });

    testWidgets('(a4) renders EmptyWorkspaceDetail CTAs cleanly at Expanded 1280x800',
        (tester) async {
      await mountShell(tester, size: const Size(1280, 800));

      expect(find.text('Tạo hội thoại'), findsOneWidget);
      expect(find.text('Tìm kiếm (Ctrl+K)'), findsOneWidget);
      final canvasBox = tester.widget<ColoredBox>(
        find
            .descendant(
              of: find.byType(AdaptiveWorkspaceShell),
              matching: find.byWidgetPredicate(
                (w) => w is ColoredBox && w.color == AppSemanticColors.light.chatCanvasSurface,
              ),
            )
            .first,
      );
      expect(canvasBox.color, AppSemanticColors.light.chatCanvasSurface);
      expect(tester.takeException(), isNull);
    });

    testWidgets(
      '(w5) ConversationMasterPane AppSearchField displays ⌘K on macOS and Ctrl+K on Windows/Linux',
      (tester) async {
        Future<void> pumpMasterForPlatform(TargetPlatform platform) async {
          await tester.pumpWidget(
            MaterialApp(
              theme: AppTheme.light().copyWith(platform: platform),
              home: Scaffold(
                body: SizedBox(
                  width: 320,
                  height: 600,
                  child: ConversationMasterPane(
                    conversationsAsync: const AsyncData<List<ConversationSummaryDto>>(
                      <ConversationSummaryDto>[],
                    ),
                    connectionState: ConnectionStateDto.connected,
                    onSelectConversation: (_) {},
                    onCreateConversation: () {},
                    onRefresh: () async {},
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();
        }

        await pumpMasterForPlatform(TargetPlatform.macOS);
        expect(find.byType(AppSearchField), findsOneWidget);
        expect(
          find.descendant(of: find.byType(AppSearchField), matching: find.text('⌘K')),
          findsOneWidget,
        );
        expect(find.text('Ctrl+K'), findsNothing);

        await pumpMasterForPlatform(TargetPlatform.windows);
        expect(
          find.descendant(of: find.byType(AppSearchField), matching: find.text('Ctrl+K')),
          findsOneWidget,
        );
        expect(find.text('⌘K'), findsNothing);

        await pumpMasterForPlatform(TargetPlatform.linux);
        expect(
          find.descendant(of: find.byType(AppSearchField), matching: find.text('Ctrl+K')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      '(d) handles Ctrl+K quick search, Escape LIFO, and Group SFU button disabled on removal',
      (tester) async {
        var groupCallTriggered = false;
        await mountShell(
          tester,
          size: const Size(1280, 800),
          initialConversationId: 'g-backend',
          initialIsGroup: true,
          onStartGroupSfuCall: () => groupCallTriggered = true,
        );

        // Tap "Họp nhóm SFU" button -> callback fires + Semantics verified.
        expect(find.bySemanticsLabel('Bắt đầu họp nhóm video SFU'), findsOneWidget);
        await tester.tap(find.text('Họp nhóm SFU'));
        await tester.pump();
        expect(groupCallTriggered, isTrue);

        // Ctrl+K focuses quick search field in master pane.
        await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
        await tester.sendKeyEvent(LogicalKeyboardKey.keyK);
        await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
        await tester.pumpAndSettle();

        final searchField = tester.widget<TextField>(find.byType(TextField).first);
        expect(searchField.focusNode?.hasFocus, isTrue);

        // First Escape clears/unfocuses search while keeping GroupInspector open.
        await tester.sendKeyEvent(LogicalKeyboardKey.escape);
        await tester.pumpAndSettle();
        expect(searchField.focusNode?.hasFocus, isFalse);
        expect(find.byType(GroupInspectorPanel), findsOneWidget);

        // Second Escape closes GroupInspector.
        await tester.sendKeyEvent(LogicalKeyboardKey.escape);
        await tester.pumpAndSettle();
        expect(find.byType(GroupInspectorPanel), findsNothing);

        // ConversationRemovedEvent disables the group SFU call button cleanly.
        events.add(const ConversationRemovedEvent(conversationId: 'g-backend'));
        await tester.pumpAndSettle();
        final sfuButton = tester.widget<FilledButton>(
          find.ancestor(
            of: find.text('Họp nhóm SFU'),
            matching: find.bySubtype<FilledButton>(),
          ),
        );
        expect(sfuButton.onPressed, isNull);
      },
    );
  });
}
