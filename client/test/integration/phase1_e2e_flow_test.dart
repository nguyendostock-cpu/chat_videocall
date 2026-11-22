import 'dart:async';

import 'package:chat_client/app/app.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

void _stubInitialSdk(_MockChatCoreSdk sdk, Stream<CoreEvent> events) {
  const user = UserProfileDto(
    id: 'u-alice',
    username: 'alice',
    displayName: 'Alice Nguyễn',
    email: 'alice@example.com',
  );
  when(() => sdk.events).thenAnswer((_) => events);
  when(
    () => sdk.authLogin(
      identifier: 'alice',
      password: 'Str0ng!Password123',
    ),
  ).thenAnswer(
    (_) async => const AuthSessionDto(user: user, deviceId: 'dev-win-1'),
  );
  when(() => sdk.listConversations(limit: 50)).thenAnswer(
    (_) async => const <ConversationSummaryDto>[
      ConversationSummaryDto(
        id: 'conv-e2e',
        isGroup: true,
        title: 'Phòng Nền Tảng GĐ1',
        unreadCount: 1,
        lastMessagePreview: 'Đồng bộ dữ liệu ĐỒNG HỒ',
        lastMessageAtMs: 1700000100,
      ),
    ],
  );
  when(
    () => sdk.getMessagesPage(
      conversationId: 'conv-e2e',
      direction: any(named: 'direction'),
      limit: any(named: 'limit'),
      anchorRowId: any(named: 'anchorRowId'),
    ),
  ).thenAnswer(
    (_) async => const <MessageDto>[
      MessageDto(
        localRowId: 10,
        serverMsgId: 'srv-10',
        conversationId: 'conv-e2e',
        senderId: 'u-bob',
        seqId: 10,
        bodyText: 'Đồng bộ dữ liệu ĐỒNG HỒ',
        sendStatus: 'SENT',
        createdAtMs: 1700000100,
      ),
    ],
  );
  when(
    () => sdk.markConversationRead(
      conversationId: any(named: 'conversationId'),
      seqId: any(named: 'seqId'),
    ),
  ).thenAnswer((_) async {});
  when(
    () => sdk.sendTextMessage(
      conversationId: 'conv-e2e',
      bodyText: 'Tin nhắn kiểm thử E2E',
    ),
  ).thenAnswer(
    (_) async => const MessageDto(
      localRowId: 11,
      clientMsgId: 'cli-11',
      conversationId: 'conv-e2e',
      senderId: 'u-alice',
      bodyText: 'Tin nhắn kiểm thử E2E',
      sendStatus: 'SENDING',
      createdAtMs: 1700000200,
    ),
  );
  when(
    () => sdk.searchMessagesFts(
      query: 'dong ho',
      limit: 30,
      offset: 0,
      conversationId: any(named: 'conversationId'),
    ),
  ).thenAnswer(
    (_) async => const <FtsSearchHitDto>[
      FtsSearchHitDto(
        localRowId: 10,
        serverMsgId: 'srv-10',
        conversationId: 'conv-e2e',
        snippet: 'Đồng bộ dữ liệu <b>ĐỒNG HỒ</b>',
        createdAtMs: 1700000100,
      ),
    ],
  );
}

void main() {
  setUpAll(() {
    registerFallbackValue(PageDirection.before);
  });

  group('Phase 1 End-to-End FSD User Journey', () {
    testWidgets(
      'should complete login, chat send, epoch/revoke live events, and force logout',
      (tester) async {
        // Arrange
        final sdk = _MockChatCoreSdk();
        final events = StreamController<CoreEvent>.broadcast();
        addTearDown(events.close);
        _stubInitialSdk(sdk, events.stream);

        await tester.pumpWidget(
          ProviderScope(
            overrides: <Override>[chatCoreSdkProvider.overrideWithValue(sdk)],
            child: const ChatClientApp(),
          ),
        );
        await tester.pumpAndSettle();

        // Assert unauthenticated redirect to LoginPage
        expect(find.text('Đăng nhập'), findsWidgets);

        // Act 1: Login -> navigates to ConversationListPage
        final fields = find.byType(TextFormField);
        await tester.enterText(fields.at(0), 'alice');
        await tester.enterText(fields.at(1), 'Str0ng!Password123');
        await tester.tap(find.widgetWithText(FilledButton, 'Đăng nhập'));
        await tester.pumpAndSettle();

        expect(find.text('Phòng Nền Tảng GĐ1'), findsOneWidget);

        // Act 2: Enter ChatRoomPage & send optimistic message
        await tester.tap(find.text('Phòng Nền Tảng GĐ1'));
        await tester.pumpAndSettle();
        expect(find.text('Đồng bộ dữ liệu ĐỒNG HỒ'), findsOneWidget);

        await tester.enterText(find.byType(TextField), 'Tin nhắn kiểm thử E2E');
        await tester.tap(find.byIcon(Icons.send));
        await tester.pumpAndSettle();
        expect(find.text('Tin nhắn kiểm thử E2E'), findsOneWidget);

        // Act 3: Push live TIMELINE_EPOCH_RESET marker & revocation event via StreamSink
        events.add(
          const TimelineMarkerInsertedEvent(
            conversationId: 'conv-e2e',
            kind: TimelineMarkerKind.epochReset,
          ),
        );
        events.add(
          const MessageRevokedEvent(
            conversationId: 'conv-e2e',
            serverMsgId: 'srv-10',
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.text(L10nKeys.resolve(L10nKeys.infoSyncEpochReset)),
          findsOneWidget,
        );
        expect(find.text('Tin nhắn đã được thu hồi'), findsOneWidget);

        // Act 4: Push ForceLoggedOutEvent(sessionRevoked) -> immediate redirect to LoginPage
        events.add(
          const ForceLoggedOutEvent(
            code: CoreErrorCode.sessionRevoked,
            userHintKey: L10nKeys.errorSessionRevoked,
          ),
        );
        await tester.pumpAndSettle();

        // Assert session cleared and SESSION_REVOKED banner displayed on LoginPage
        expect(find.text('Đăng nhập'), findsWidgets);
        expect(
          find.text(L10nKeys.resolve(L10nKeys.errorSessionRevoked)),
          findsOneWidget,
        );
      },
    );
  });
}
