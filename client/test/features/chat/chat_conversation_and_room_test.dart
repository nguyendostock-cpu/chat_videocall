import 'dart:async';

import 'package:chat_client/entities/conversation/conversation_list_provider.dart';
import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/pages/chat/conversation_list_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/widgets/chat/chat_room_dialogs.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../../support/call_e2e_harness.dart';

void main() {
  late MockChatCoreSdk sdk;
  late StreamController<CoreEvent> eventsController;

  setUpAll(() {
    registerFallbackValue(PageDirection.before);
  });

  setUp(() {
    sdk = MockChatCoreSdk();
    eventsController = StreamController<CoreEvent>.broadcast();
    when(() => sdk.events).thenAnswer((_) => eventsController.stream);
    when(
      () => sdk.markConversationRead(
        conversationId: any(named: 'conversationId'),
        seqId: any(named: 'seqId'),
      ),
    ).thenAnswer((_) async {});
  });

  tearDown(() async {
    await eventsController.close();
  });

  group('ConversationListController & Page', () {
    test('should remove conversation when ConversationRemovedEvent arrives', () async {
      // Arrange
      when(() => sdk.listConversations(limit: 50)).thenAnswer(
        (_) async => const <ConversationSummaryDto>[
          ConversationSummaryDto(
            id: 'c1',
            isGroup: true,
            title: 'Engineering',
            unreadCount: 2,
            lastMessageAtMs: 200,
          ),
          ConversationSummaryDto(
            id: 'c2',
            isGroup: false,
            title: 'Bob',
            unreadCount: 0,
            lastMessageAtMs: 100,
          ),
        ],
      );
      final container = ProviderContainer(
        overrides: <Override>[chatCoreSdkProvider.overrideWithValue(sdk)],
      );
      addTearDown(container.dispose);

      container.listen(coreEventsProvider, (_, __) {});
      container.listen(conversationListProvider, (_, __) {});
      final initial = await container.read(conversationListProvider.future);
      expect(initial.length, 2);

      // Act
      eventsController.add(const ConversationRemovedEvent(conversationId: 'c1'));
      await Future<void>.delayed(Duration.zero);

      // Assert
      final updated = container.read(conversationListProvider).value ?? <ConversationSummaryDto>[];
      expect(updated.map((e) => e.id).toList(), <String>['c2']);
    });

    testWidgets('should render cold-start conversations from local cache', (tester) async {
      // Arrange
      when(() => sdk.listConversations(limit: 50)).thenAnswer(
        (_) async => const <ConversationSummaryDto>[
          ConversationSummaryDto(
            id: 'c1',
            isGroup: true,
            title: 'Nhóm Dự Án',
            unreadCount: 3,
            lastMessagePreview: 'Xin chào mọi người',
            lastMessageAtMs: 500,
          ),
        ],
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: <Override>[chatCoreSdkProvider.overrideWithValue(sdk)],
          child: const MaterialApp(home: ConversationListPage()),
        ),
      );

      // Act
      await tester.pumpAndSettle();

      // Assert
      expect(find.text('Nhóm Dự Án'), findsOneWidget);
      expect(find.text('Xin chào mọi người'), findsOneWidget);
      expect(find.text('3'), findsOneWidget);
    });
  });

  group('ChatRoomController & Page', () {
    test('should track MEDIA_EXPIRED when downloadMedia throws mediaExpired', () async {
      // Arrange
      const args = ChatRoomArgs(conversationId: 'c1');
      when(
        () => sdk.getMessagesPage(
          conversationId: 'c1',
          direction: PageDirection.before,
          limit: 50,
        ),
      ).thenAnswer((_) async => <MessageDto>[]);
      when(() => sdk.downloadMediaFile('media-old')).thenThrow(
        const CoreError(
          code: CoreErrorCode.mediaExpired,
          isRetryable: false,
          userHintKey: L10nKeys.errorMediaExpired,
        ),
      );
      final container = ProviderContainer(
        overrides: <Override>[chatCoreSdkProvider.overrideWithValue(sdk)],
      );
      addTearDown(container.dispose);
      await Future<void>.delayed(Duration.zero);

      // Act
      final path = await container.read(chatRoomProvider(args).notifier).downloadMedia('media-old');

      // Assert
      expect(path, isNull);
      final state = container.read(chatRoomProvider(args));
      expect(state.mediaExpiredIds.contains('media-old'), isTrue);
      expect(state.errorMessage, L10nKeys.resolve(L10nKeys.errorMediaExpired));
    });

    testWidgets(
      'should render outbox retry button, markers, systemEvent, and media expired UI',
      (tester) async {
        // Arrange
        const args = ChatRoomArgs(conversationId: 'c1');
        when(
          () => sdk.getMessagesPage(
            conversationId: 'c1',
            direction: PageDirection.before,
            limit: 50,
          ),
        ).thenAnswer(
          (_) async => const <MessageDto>[
            MessageDto(
              localRowId: 1,
              conversationId: 'c1',
              senderId: 'u1',
              clientMsgId: 'cm-failed',
              bodyText: 'Tin gửi lỗi',
              sendStatus: 'FAILED',
              createdAtMs: 1000,
            ),
            MessageDto(
              localRowId: 2,
              conversationId: 'c1',
              senderId: 'system',
              seqId: 5,
              seqSubOrder: 1,
              sendStatus: 'SENT',
              createdAtMs: 2000,
              markerKind: TimelineMarkerKind.syncGapExpired,
            ),
            MessageDto(
              localRowId: 3,
              conversationId: 'c1',
              senderId: 'system',
              msgType: MessageTypeDto.systemGroup,
              seqId: 6,
              sendStatus: 'SENT',
              createdAtMs: 3000,
              systemEvent: ConversationEventDto(
                conversationId: 'c1',
                eventKind: 'MEMBER_ADDED',
                actorUserId: 'u1',
                targetUserId: 'u2',
                timelineEpoch: 1,
                seqId: 6,
              ),
            ),
            MessageDto(
              localRowId: 4,
              conversationId: 'c1',
              senderId: 'u2',
              msgType: MessageTypeDto.media,
              seqId: 7,
              mediaId: 'm-expired',
              media: MediaMetadataDto(
                mediaId: 'm-expired',
                fileName: 'report.pdf',
                mimeType: 'application/pdf',
                sizeBytes: 2048,
              ),
              sendStatus: 'SENT',
              createdAtMs: 4000,
            ),
          ],
        );
        when(() => sdk.retryOutboxMessage('cm-failed')).thenAnswer((_) async {});
        when(() => sdk.downloadMediaFile('m-expired')).thenThrow(
          const CoreError(
            code: CoreErrorCode.mediaExpired,
            isRetryable: false,
            userHintKey: L10nKeys.errorMediaExpired,
          ),
        );

        await tester.pumpWidget(
          ProviderScope(
            overrides: <Override>[
              chatCoreSdkProvider.overrideWithValue(sdk),
              mediaFilePathPickerProvider.overrideWithValue((_) async => '/tmp/photo.jpg'),
            ],
            child: MaterialApp(
              home: ChatRoomPage(conversationId: args.conversationId),
            ),
          ),
        );
        await tester.pumpAndSettle();

        // Assert initial timeline rendering
        expect(find.text('Tin gửi lỗi'), findsOneWidget);
        expect(find.text('Thử lại'), findsOneWidget);
        expect(find.text(L10nKeys.resolve(L10nKeys.infoSyncGapExpired)), findsOneWidget);
        expect(find.text('u2 đã được thêm vào nhóm'), findsOneWidget);
        expect(find.text('report.pdf'), findsOneWidget);

        // Act: tap retry outbox and tap expired media
        await tester.tap(find.text('Thử lại'));
        await tester.pump();
        verify(() => sdk.retryOutboxMessage('cm-failed')).called(1);

        await tester.tap(find.text('report.pdf'));
        await tester.pumpAndSettle();

        // Assert MEDIA_EXPIRED dialog
        expect(find.text(L10nKeys.resolve(L10nKeys.errorMediaExpired)), findsWidgets);
      },
    );
  });
}
