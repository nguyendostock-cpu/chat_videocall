import 'dart:async';

import 'package:chat_client/app/app.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

void main() {
  group('ChatClientApp smoke test', () {
    testWidgets('should redirect unauthenticated app to login screen cleanly', (tester) async {
      // Arrange
      final sdk = _MockChatCoreSdk();
      final controller = StreamController<CoreEvent>.broadcast();
      addTearDown(controller.close);
      when(() => sdk.events).thenAnswer((_) => controller.stream);

      await tester.pumpWidget(
        ProviderScope(
          overrides: [
            chatCoreSdkProvider.overrideWithValue(sdk),
          ],
          child: const ChatClientApp(),
        ),
      );

      // Act
      await tester.pumpAndSettle();

      // Assert
      expect(find.text('Chat & Video Call'), findsOneWidget);
      expect(find.text('Đăng nhập'), findsWidgets);
    });
  });

  group('L10nKeys & CoreErrorCode contract', () {
    test('should expose all 17 canonical error codes and resolve hint keys', () {
      // Arrange & Act
      final codeCount = CoreErrorCode.values.length;
      final revokedMsg = L10nKeys.resolve(L10nKeys.errorSessionRevoked);
      final unknownFallback = L10nKeys.resolve('error.unknown.key');

      // Assert
      expect(codeCount, 17);
      expect(revokedMsg, isNotEmpty);
      expect(unknownFallback, L10nKeys.resolve(L10nKeys.errorInternal));
    });
  });
}
