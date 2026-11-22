import 'dart:async';

import 'package:chat_client/entities/message/message_timeline.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

void main() {
  group('SessionController', () {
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

    test('should clear session even if authLogout throws during logout', () async {
      // Arrange
      const session = AuthSessionDto(
        user: UserProfileDto(id: 'u1', username: 'alice', displayName: 'Alice'),
        deviceId: 'd1',
      );
      when(() => sdk.authLogout()).thenThrow(Exception('network error'));
      final container = ProviderContainer(
        overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
      );
      addTearDown(container.dispose);

      container.read(sessionProvider.notifier).setSession(session);
      expect(container.read(authSessionProvider), isNotNull);

      // Act
      await container.read(sessionProvider.notifier).logout();

      // Assert
      expect(container.read(authSessionProvider), isNull);
    });

    test('should clear session and expose banner key on ForceLoggedOutEvent', () async {
      // Arrange
      const session = AuthSessionDto(
        user: UserProfileDto(id: 'u1', username: 'alice', displayName: 'Alice'),
        deviceId: 'd1',
      );
      final container = ProviderContainer(
        overrides: [chatCoreSdkProvider.overrideWithValue(sdk)],
      );
      addTearDown(container.dispose);

      container.listen(coreEventsProvider, (_, __) {});
      container.read(sessionProvider.notifier).setSession(session);

      // Act
      eventsController.add(
        const ForceLoggedOutEvent(
          code: CoreErrorCode.sessionCompromised,
          userHintKey: L10nKeys.errorSessionCompromised,
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert
      final state = container.read(sessionProvider);
      expect(state.session, isNull);
      expect(state.forceLogoutBannerKey, L10nKeys.errorSessionCompromised);
    });

    test('should hydrate initial offline session from initialAuthSessionProvider', () {
      // Arrange
      const restored = AuthSessionDto(
        user: UserProfileDto(id: 'u-cold', username: 'coldstart', displayName: 'Cold Start'),
        deviceId: 'd-cold',
      );
      final container = ProviderContainer(
        overrides: [
          chatCoreSdkProvider.overrideWithValue(sdk),
          initialAuthSessionProvider.overrideWithValue(restored),
        ],
      );
      addTearDown(container.dispose);

      // Act
      final current = container.read(authSessionProvider);

      // Assert
      expect(current, isNotNull);
      expect(current!.user.id, 'u-cold');
      expect(current.deviceId, 'd-cold');
    });
  });

  group('message_timeline helpers', () {
    test('should deduplicate and sort messages by epoch, seqId, and createdAtMs', () {
      // Arrange
      const older = MessageDto(
        localRowId: 1,
        serverMsgId: 's1',
        conversationId: 'c1',
        senderId: 'u1',
        seqId: 10,
        bodyText: 'First',
        sendStatus: 'SENT',
        createdAtMs: 1000,
      );
      const pending = MessageDto(
        localRowId: 2,
        clientMsgId: 'cm1',
        conversationId: 'c1',
        senderId: 'u1',
        bodyText: 'Pending',
        sendStatus: 'SENDING',
        createdAtMs: 2000,
      );
      const olderUpdated = MessageDto(
        localRowId: 1,
        serverMsgId: 's1',
        conversationId: 'c1',
        senderId: 'u1',
        seqId: 10,
        bodyText: 'First edited',
        sendStatus: 'SENT',
        createdAtMs: 1000,
      );

      // Act
      final merged = mergeAndSortMessages(
        const <MessageDto>[pending, older, olderUpdated],
      );

      // Assert
      expect(merged.length, 2);
      expect(merged.first.bodyText, 'First edited');
      expect(merged.last.clientMsgId, 'cm1');
    });

    test('should scrub body and media when marking message revoked', () {
      // Arrange
      const msg = MessageDto(
        localRowId: 1,
        serverMsgId: 's1',
        conversationId: 'c1',
        senderId: 'u1',
        bodyText: 'Secret text',
        mediaId: 'm1',
        sendStatus: 'SENT',
        createdAtMs: 1000,
      );

      // Act
      final revoked = markMessageRevoked(const <MessageDto>[msg], 's1', 9999);

      // Assert
      expect(revoked.single.revokedAtMs, 9999);
      expect(revoked.single.bodyText, isNull);
      expect(revoked.single.mediaId, isNull);
    });
  });
}
