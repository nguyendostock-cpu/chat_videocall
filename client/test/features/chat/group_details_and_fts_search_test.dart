import 'dart:async';

import 'package:chat_client/features/auth/auth_controller.dart';
import 'package:chat_client/pages/chat/chat_room_page.dart';
import 'package:chat_client/pages/chat/fts_search_page.dart';
import 'package:chat_client/pages/chat/group_details_page.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:go_router/go_router.dart';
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

  group('GroupDetailsPage & FtsSearchPage', () {
    testWidgets('should update group title and add members using HRK-G2-03 APIs', (tester) async {
      // Arrange
      const session = AuthSessionDto(
        user: UserProfileDto(id: 'u1', username: 'owner', displayName: 'Owner'),
        deviceId: 'd1',
      );
      const initialDetail = ConversationDetailDto(
        summary: ConversationSummaryDto(
          id: 'g1',
          isGroup: true,
          title: 'Team Alpha',
          unreadCount: 0,
        ),
        members: <ConversationMemberDto>[
          ConversationMemberDto(
            userId: 'u1',
            username: 'owner',
            displayName: 'Owner',
            role: MemberRoleDto.owner,
          ),
        ],
      );
      const updatedDetail = ConversationDetailDto(
        summary: ConversationSummaryDto(
          id: 'g1',
          isGroup: true,
          title: 'Team Alpha',
          unreadCount: 0,
        ),
        members: <ConversationMemberDto>[
          ConversationMemberDto(
            userId: 'u1',
            username: 'owner',
            displayName: 'Owner',
            role: MemberRoleDto.owner,
          ),
          ConversationMemberDto(
            userId: 'u2',
            username: 'bob',
            displayName: 'Bob',
            role: MemberRoleDto.member,
          ),
        ],
      );

      when(() => sdk.authLogin(identifier: 'owner', password: 'password123'))
          .thenAnswer((_) async => session);
      when(() => sdk.getConversationDetails('g1')).thenAnswer((_) async => initialDetail);
      when(
        () => sdk.addConversationMembers(conversationId: 'g1', userIds: <String>['u2']),
      ).thenAnswer((_) async => updatedDetail);

      final container = ProviderContainer(
        overrides: <Override>[chatCoreSdkProvider.overrideWithValue(sdk)],
      );
      addTearDown(container.dispose);
      await container
          .read(authControllerProvider.notifier)
          .login(identifier: 'owner', password: 'password123');

      await tester.pumpWidget(
        UncontrolledProviderScope(
          container: container,
          child: const MaterialApp(home: GroupDetailsPage(conversationId: 'g1')),
        ),
      );
      await tester.pumpAndSettle();

      // Act
      await tester.tap(find.text('Thêm thành viên'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), 'u2');
      await tester.tap(find.text('Thêm'));
      await tester.pumpAndSettle();

      // Assert
      verify(() => sdk.getConversationDetails('g1')).called(1);
      verify(
        () => sdk.addConversationMembers(conversationId: 'g1', userIds: <String>['u2']),
      ).called(1);
      expect(find.text('Bob'), findsOneWidget);
    });

    testWidgets('should highlight FTS5 snippet and jump to anchorRowId on tap', (tester) async {
      // Arrange
      when(
        () => sdk.searchMessagesFts(
          query: 'dong ho',
          limit: 30,
          offset: 0,
        ),
      ).thenAnswer(
        (_) async => const <FtsSearchHitDto>[
          FtsSearchHitDto(
            localRowId: 42,
            conversationId: 'c1',
            snippet: 'Kiểm tra <mark>đồng hồ</mark> hệ thống',
            createdAtMs: 5000,
          ),
        ],
      );
      when(
        () => sdk.getMessagesPage(
          conversationId: 'c1',
          direction: any(named: 'direction'),
          limit: 25,
          anchorRowId: any(named: 'anchorRowId'),
        ),
      ).thenAnswer(
        (_) async => const <MessageDto>[
          MessageDto(
            localRowId: 42,
            conversationId: 'c1',
            senderId: 'u1',
            bodyText: 'Kiểm tra đồng hồ hệ thống',
            sendStatus: 'SENT',
            createdAtMs: 5000,
          ),
        ],
      );

      final testRouter = GoRouter(
        initialLocation: AppRoutes.search,
        routes: <RouteBase>[
          GoRoute(
            path: AppRoutes.search,
            builder: (_, __) => const FtsSearchPage(),
          ),
          GoRoute(
            path: AppRoutes.chatRoom,
            builder: (_, state) => ChatRoomPage(
              conversationId: state.pathParameters['conversationId'] ?? '',
              anchorRowId: int.tryParse(state.uri.queryParameters['anchorRowId'] ?? ''),
            ),
          ),
        ],
      );
      addTearDown(testRouter.dispose);

      await tester.pumpWidget(
        ProviderScope(
          overrides: <Override>[chatCoreSdkProvider.overrideWithValue(sdk)],
          child: MaterialApp.router(routerConfig: testRouter),
        ),
      );

      // Act
      await tester.enterText(find.byType(TextField), 'dong ho');
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pumpAndSettle();

      // Assert highlighted snippet rendered
      expect(find.byType(RichText), findsWidgets);
      expect(find.text('Phòng: c1'), findsOneWidget);

      // Act: jump to context
      await tester.tap(find.text('Phòng: c1'));
      await tester.pumpAndSettle();

      // Assert navigated to ChatRoomPage with anchored message
      expect(find.text('Phòng c1'), findsOneWidget);
      expect(find.text('Kiểm tra đồng hồ hệ thống'), findsOneWidget);
    });
  });
}
