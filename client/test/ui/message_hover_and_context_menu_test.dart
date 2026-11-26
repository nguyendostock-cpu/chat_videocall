import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_empty_state.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/chat/message_bubble_list.dart';
import 'package:chat_client/widgets/chat/message_composer_bar.dart';
import 'package:chat_client/widgets/chat/message_hover_toolbar.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

class _AnyLocaleMaterialLocalizationsDelegate
    extends LocalizationsDelegate<MaterialLocalizations> {
  const _AnyLocaleMaterialLocalizationsDelegate();

  @override
  bool isSupported(Locale locale) => true;

  @override
  Future<MaterialLocalizations> load(Locale locale) =>
      DefaultMaterialLocalizations.load(const Locale('en', 'US'));

  @override
  bool shouldReload(_AnyLocaleMaterialLocalizationsDelegate old) => false;
}

Widget _withViLocale(Widget child) => Builder(
      builder: (context) => Localizations.override(
        context: context,
        locale: const Locale('vi'),
        delegates: const <LocalizationsDelegate<dynamic>>[
          _AnyLocaleMaterialLocalizationsDelegate(),
        ],
        child: child,
      ),
    );

void main() {
  group('Desktop Hover Toolbar, Context Menu & Composer Shortcuts', () {
    testWidgets(
      '(c1) displays MessageHoverToolbar on mouse hover and handles copy/edit/revoke/report',
      (tester) async {
        final nowMs = DateTime.now().millisecondsSinceEpoch;
        MessageDto? editedMsg;
        String? revokedId;
        MessageDto? copiedMsg;
        MessageDto? reportedMsg;

        final messages = <MessageDto>[
          MessageDto(
            localRowId: 1,
            serverMsgId: 'srv-mine',
            conversationId: 'c1',
            senderId: 'u-me',
            bodyText: 'Tin nhắn của tôi',
            sendStatus: 'SENT',
            createdAtMs: nowMs,
          ),
          MessageDto(
            localRowId: 2,
            serverMsgId: 'srv-other',
            conversationId: 'c1',
            senderId: 'u-other',
            bodyText: 'Tin nhắn đối phương',
            sendStatus: 'SENT',
            createdAtMs: nowMs,
          ),
        ];

        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light().copyWith(platform: TargetPlatform.windows),
            home: Scaffold(
              body: MessageBubbleList(
                messages: messages,
                currentUserId: 'u-me',
                currentUserRole: MemberRoleDto.member,
                highlightedRowId: null,
                mediaExpiredIds: const <String>{},
                hasMoreOlder: false,
                isLoadingMore: false,
                onLoadOlder: () {},
                onRetryOutbox: (_) {},
                onEditMessage: (m) => editedMsg = m,
                onRevokeMessage: (id) => revokedId = id,
                onOpenMedia: (_) {},
                onCopyMessage: (m) => copiedMsg = m,
                onReportMessage: (m) => reportedMsg = m,
              ),
            ),
          ),
        );

        // Hover over my message bubble -> shows Edit, Revoke, Copy (no Report).
        final gesture = await tester.createGesture(kind: PointerDeviceKind.mouse);
        await gesture.addPointer(location: Offset.zero);
        addTearDown(gesture.removePointer);
        await gesture.moveTo(tester.getCenter(find.text('Tin nhắn của tôi')));
        await tester.pumpAndSettle();

        expect(find.byType(MessageHoverToolbar), findsOneWidget);
        expect(find.byIcon(Icons.edit_outlined), findsOneWidget);
        expect(find.byIcon(Icons.undo), findsOneWidget);
        expect(find.byIcon(Icons.copy_outlined), findsOneWidget);
        expect(find.byIcon(Icons.flag_outlined), findsNothing);

        await tester.tap(find.byIcon(Icons.edit_outlined));
        await tester.pump();
        expect(editedMsg?.serverMsgId, 'srv-mine');

        await tester.tap(find.byIcon(Icons.copy_outlined));
        await tester.pumpAndSettle();
        expect(copiedMsg?.serverMsgId, 'srv-mine');

        await tester.tap(find.byIcon(Icons.undo));
        await tester.pump();
        expect(revokedId, 'srv-mine');

        // Move hover to peer message -> shows Copy and Report (no Edit/Revoke for MEMBER).
        await gesture.moveTo(tester.getCenter(find.text('Tin nhắn đối phương')));
        await tester.pumpAndSettle();
        expect(find.byIcon(Icons.flag_outlined), findsOneWidget);
        await tester.tap(find.byIcon(Icons.flag_outlined));
        await tester.pump();
        expect(reportedMsg?.serverMsgId, 'srv-other');
      },
    );

    testWidgets('(c2) opens right-click context menu on desktop and >=48dp sheet on mobile', (
      tester,
    ) async {
      final nowMs = DateTime.now().millisecondsSinceEpoch;
      MessageDto? reportedMsg;

      final messages = <MessageDto>[
        MessageDto(
          localRowId: 10,
          serverMsgId: 'srv-peer',
          conversationId: 'c1',
          senderId: 'u-other',
          bodyText: 'Nội dung cần báo cáo',
          sendStatus: 'SENT',
          createdAtMs: nowMs,
        ),
      ];

      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light().copyWith(platform: TargetPlatform.windows),
          home: Scaffold(
            body: MessageBubbleList(
              messages: messages,
              currentUserId: 'u-me',
              currentUserRole: MemberRoleDto.admin,
              highlightedRowId: null,
              mediaExpiredIds: const <String>{},
              hasMoreOlder: false,
              isLoadingMore: false,
              onLoadOlder: () {},
              onRetryOutbox: (_) {},
              onEditMessage: (_) {},
              onRevokeMessage: (_) {},
              onOpenMedia: (_) {},
              onReportMessage: (m) => reportedMsg = m,
            ),
          ),
        ),
      );

      // Right-click on peer bubble -> PopupMenu with Thu hồi (admin), Sao chép, Báo cáo.
      await tester.tapAt(
        tester.getCenter(find.text('Nội dung cần báo cáo')),
        buttons: kSecondaryButton,
      );
      await tester.pumpAndSettle();

      expect(find.text('Thu hồi'), findsOneWidget);
      expect(find.text('Sao chép'), findsOneWidget);
      expect(find.text('Báo cáo'), findsOneWidget);

      await tester.tap(find.text('Báo cáo'));
      await tester.pumpAndSettle();
      expect(reportedMsg?.serverMsgId, 'srv-peer');

      // Long press opens modal bottom sheet with >= 48dp items.
      await tester.longPress(find.text('Nội dung cần báo cáo'));
      await tester.pumpAndSettle();
      expect(find.text('Tùy chọn tin nhắn'), findsOneWidget);
      final reportTile = find.ancestor(of: find.text('Báo cáo'), matching: find.byType(ListTile));
      expect(tester.getSize(reportTile).height, greaterThanOrEqualTo(48.0));
      expect(find.byType(PopupMenuButton<String>), findsNothing);
    });

    testWidgets(
      '(c2b) hides raw UUIDs in system events & media attachments and renders date separator',
      (tester) async {
        const rawUuid = 'aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee';
        final nowMs = DateTime.now().millisecondsSinceEpoch;
        final messages = <MessageDto>[
          MessageDto(
            localRowId: 20,
            conversationId: 'g-1',
            senderId: rawUuid,
            msgType: MessageTypeDto.systemGroup,
            sendStatus: 'SENT',
            createdAtMs: nowMs,
            systemEvent: const ConversationEventDto(
              conversationId: 'g-1',
              eventKind: 'MEMBER_ADDED',
              actorUserId: rawUuid,
              targetUserId: rawUuid,
              timelineEpoch: 1,
              seqId: 1,
            ),
          ),
          MessageDto(
            localRowId: 21,
            serverMsgId: 'srv-media-1',
            conversationId: 'g-1',
            senderId: 'u-other',
            msgType: MessageTypeDto.media,
            mediaId: rawUuid,
            sendStatus: 'SENT',
            createdAtMs: nowMs,
          ),
        ];

        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light(),
            home: _withViLocale(
              Scaffold(
                body: MessageBubbleList(
                  messages: messages,
                  currentUserId: 'u-me',
                  isGroup: true,
                  highlightedRowId: null,
                  mediaExpiredIds: const <String>{},
                  hasMoreOlder: false,
                  isLoadingMore: false,
                  onLoadOlder: () {},
                  onRetryOutbox: (_) {},
                  onEditMessage: (_) {},
                  onRevokeMessage: (_) {},
                  onOpenMedia: (_) {},
                ),
              ),
            ),
          ),
        );

        expect(find.text('Hôm nay'), findsOneWidget);
        expect(find.text('Một thành viên đã được thêm vào nhóm'), findsOneWidget);
        expect(find.text('Tệp đính kèm'), findsOneWidget);
        expect(find.textContaining(rawUuid), findsNothing);
      },
    );

    testWidgets('(c3) MessageComposerBar sends on Enter and inserts newline on Shift+Enter', (
      tester,
    ) async {
      final controller = TextEditingController();
      addTearDown(controller.dispose);
      var sendCount = 0;

      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light().copyWith(platform: TargetPlatform.windows),
          home: Scaffold(
            body: MessageComposerBar(
              controller: controller,
              enabled: true,
              onAttachMedia: () {},
              onSendText: () {
                sendCount++;
                controller.clear();
              },
            ),
          ),
        ),
      );

      await tester.tap(find.byType(TextField));
      await tester.enterText(find.byType(TextField), 'Dòng 1');
      await tester.pump();

      // Shift+Enter should NOT send.
      await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
      await tester.pump();
      expect(sendCount, 0);

      // Plain Enter sends immediately.
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pump();
      expect(sendCount, 1);
    });

    testWidgets(
      '(w5a) MessageBubbleList uses chatCanvasSurface, Welcome Card, and bottom group avatar',
      (tester) async {
        final nowMs = DateTime.now().millisecondsSinceEpoch;
        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light(),
            home: Scaffold(
              body: MessageBubbleList(
                messages: const <MessageDto>[],
                currentUserId: 'u-me',
                isGroup: true,
                roomTitle: 'Nhóm Wave 5',
                conversationId: 'g-w5',
                highlightedRowId: null,
                mediaExpiredIds: const <String>{},
                hasMoreOlder: false,
                isLoadingMore: false,
                onLoadOlder: () {},
                onRetryOutbox: (_) {},
                onEditMessage: (_) {},
                onRevokeMessage: (_) {},
                onOpenMedia: (_) {},
              ),
            ),
          ),
        );

        final emptyCanvas = tester.widget<ColoredBox>(
          find
              .descendant(of: find.byType(MessageBubbleList), matching: find.byType(ColoredBox))
              .first,
        );
        expect(emptyCanvas.color, AppSemanticColors.light.chatCanvasSurface);
        expect(find.byType(AppEmptyState), findsOneWidget);
        expect(find.byType(AppAvatar), findsOneWidget);
        expect(find.text('Chưa có tin nhắn nào. Hãy gửi lời chào đầu tiên.'), findsOneWidget);

        // Populated grouped messages from same peer: 1 avatar anchored at isLastInGroup (end).
        final grouped = <MessageDto>[
          MessageDto(
            localRowId: 1,
            serverMsgId: 'm1',
            conversationId: 'g-w5',
            senderId: 'u-minh',
            bodyText: 'Tin cụm 1',
            sendStatus: 'SENT',
            createdAtMs: nowMs,
          ),
          MessageDto(
            localRowId: 2,
            serverMsgId: 'm2',
            conversationId: 'g-w5',
            senderId: 'u-minh',
            bodyText: 'Tin cụm 2',
            sendStatus: 'SENT',
            createdAtMs: nowMs + 1000,
          ),
        ];

        await tester.pumpWidget(
          MaterialApp(
            theme: AppTheme.light(),
            home: Scaffold(
              body: MessageBubbleList(
                messages: grouped,
                currentUserId: 'u-me',
                isGroup: true,
                memberNamesById: const <String, String>{'u-minh': 'Minh'},
                highlightedRowId: null,
                mediaExpiredIds: const <String>{},
                hasMoreOlder: false,
                isLoadingMore: false,
                onLoadOlder: () {},
                onRetryOutbox: (_) {},
                onEditMessage: (_) {},
                onRevokeMessage: (_) {},
                onOpenMedia: (_) {},
              ),
            ),
          ),
        );

        final populatedCanvas = tester.widget<ColoredBox>(
          find
              .descendant(of: find.byType(MessageBubbleList), matching: find.byType(ColoredBox))
              .first,
        );
        expect(populatedCanvas.color, AppSemanticColors.light.chatCanvasSurface);
        expect(find.byType(AppAvatar), findsOneWidget);
        final avatarRow = tester.widget<Row>(
          find.ancestor(of: find.byType(AppAvatar), matching: find.byType(Row)).first,
        );
        expect(avatarRow.crossAxisAlignment, CrossAxisAlignment.end);
      },
    );

    testWidgets(
      '(w5b) MessageComposerBar keeps Icons.send and updates color via ValueListenableBuilder',
      (tester) async {
        final controller = TextEditingController();
        addTearDown(controller.dispose);
        final theme = AppTheme.light();
        var parentBuilds = 0;

        await tester.pumpWidget(
          MaterialApp(
            theme: theme,
            home: Scaffold(
              body: Builder(
                builder: (context) {
                  parentBuilds++;
                  return MessageComposerBar(
                    controller: controller,
                    enabled: true,
                    onAttachMedia: () {},
                    onSendText: () {},
                  );
                },
              ),
            ),
          ),
        );

        expect(parentBuilds, 1);
        final sendIconFinder = find.byIcon(Icons.send);
        expect(sendIconFinder, findsOneWidget);

        final sendContainerFinder = find.ancestor(
          of: sendIconFinder,
          matching: find.byType(AnimatedContainer),
        );
        final emptyDecoration =
            tester.widget<AnimatedContainer>(sendContainerFinder).decoration! as BoxDecoration;
        expect(emptyDecoration.color, theme.colorScheme.surfaceContainerHigh);
        final emptyBtn = tester.widget<IconButton>(
          find.ancestor(of: sendIconFinder, matching: find.byType(IconButton)),
        );
        expect(emptyBtn.onPressed, isNull);

        await tester.enterText(find.byType(TextField), 'Xin chào Wave 5');
        await tester.pumpAndSettle();

        expect(parentBuilds, 1);
        expect(sendIconFinder, findsOneWidget);
        final activeDecoration =
            tester.widget<AnimatedContainer>(sendContainerFinder).decoration! as BoxDecoration;
        expect(activeDecoration.color, theme.colorScheme.primary);
        final activeBtn = tester.widget<IconButton>(
          find.ancestor(of: sendIconFinder, matching: find.byType(IconButton)),
        );
        expect(activeBtn.onPressed, isNotNull);
      },
    );
  });
}
