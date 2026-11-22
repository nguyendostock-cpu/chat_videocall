import 'dart:async';

import 'package:chat_client/core/sdk_interface.dart';
import 'package:chat_client/features/contacts/contacts_controller.dart';
import 'package:chat_client/features/contacts/contacts_screen.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

void main() {
  late _MockChatCoreSdk sdk;
  late StreamController<CoreEvent> eventsController;

  setUp(() {
    sdk = _MockChatCoreSdk();
    eventsController = StreamController<CoreEvent>.broadcast();
    when(() => sdk.events).thenAnswer((_) => eventsController.stream);
  });

  tearDown(() async {
    await eventsController.close();
  });

  group('Contacts Controllers', () {
    test('should fetch and update profile with avatarFilePath', () async {
      // Arrange
      when(() => sdk.getMyProfile()).thenAnswer(
        (_) async => const UserProfileDto(
          id: 'u1',
          username: 'alice',
          displayName: 'Alice',
        ),
      );
      when(
        () => sdk.updateMyProfile(
          displayName: 'Alice Updated',
          avatarFilePath: '/tmp/avatar.png',
        ),
      ).thenAnswer(
        (_) async => const UserProfileDto(
          id: 'u1',
          username: 'alice',
          displayName: 'Alice Updated',
          avatarMediaId: 'media-avatar-1',
        ),
      );
      final container = ProviderContainer(
        overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
      );
      addTearDown(container.dispose);

      // Act
      final initial = await container.read(myProfileProvider.future);
      expect(initial.displayName, 'Alice');

      await container.read(myProfileProvider.notifier).updateProfile(
            displayName: 'Alice Updated',
            avatarFilePath: '/tmp/avatar.png',
          );

      // Assert
      final updated = container.read(myProfileProvider).value;
      expect(updated?.displayName, 'Alice Updated');
      expect(updated?.avatarMediaId, 'media-avatar-1');
    });

    test('should list and unblock blocked users per G1-D3', () async {
      // Arrange
      when(() => sdk.listBlockedUsers()).thenAnswer(
        (_) async => const <BlockedUserDto>[
          BlockedUserDto(
            userId: 'u-bad',
            username: 'spammer',
            displayName: 'Spammer',
            blockedAtMs: 1234,
          ),
        ],
      );
      when(() => sdk.unblockUser('u-bad')).thenAnswer((_) async {});

      final container = ProviderContainer(
        overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
      );
      addTearDown(container.dispose);

      final blocked = await container.read(blockedUsersProvider.future);
      expect(blocked.length, 1);

      // Act
      await container.read(blockedUsersProvider.notifier).unblockUser('u-bad');

      // Assert
      expect(container.read(blockedUsersProvider).value, isEmpty);
      verify(() => sdk.unblockUser('u-bad')).called(1);
    });
  });

  group('ContactsScreen Widget', () {
    testWidgets('should display profile, create invite, and unblock user', (tester) async {
      // Arrange
      when(() => sdk.getMyProfile()).thenAnswer(
        (_) async => const UserProfileDto(
          id: 'u1',
          username: 'alice',
          displayName: 'Alice Nguyen',
        ),
      );
      when(() => sdk.listBlockedUsers()).thenAnswer(
        (_) async => const <BlockedUserDto>[
          BlockedUserDto(
            userId: 'u9',
            username: 'troll',
            displayName: 'Troll User',
            blockedAtMs: 9000,
          ),
        ],
      );
      when(() => sdk.unblockUser('u9')).thenAnswer((_) async {});
      when(
        () => sdk.createInvite(
          inviteType: InviteTypeDto.directContact,
          expiresInHours: 24,
          maxUses: 1,
        ),
      ).thenAnswer(
        (_) async => const InviteDto(
          code: 'INV-1234',
          inviteType: InviteTypeDto.directContact,
          expiresAtMs: 999999,
        ),
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
          child: const MaterialApp(home: ContactsScreen()),
        ),
      );
      await tester.pumpAndSettle();

      // Assert initial profile & blocked list
      expect(find.text('Alice Nguyen'), findsOneWidget);
      expect(find.text('Troll User'), findsOneWidget);

      // Act: create invite & unblock
      await tester.tap(find.text('Tạo mã mời 1-1'));
      await tester.pumpAndSettle();
      expect(find.text('Mã: INV-1234'), findsOneWidget);

      await tester.tap(find.text('Bỏ chặn'));
      await tester.pumpAndSettle();

      // Assert
      expect(find.text('Danh sách chặn đang trống.'), findsOneWidget);
      verify(() => sdk.unblockUser('u9')).called(1);
    });
  });
}
