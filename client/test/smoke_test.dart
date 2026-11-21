import 'package:chat_client/core/l10n_keys.dart';
import 'package:chat_client/core/sdk_interface.dart';
import 'package:chat_client/main.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('ChatClientApp smoke test', () {
    testWidgets('should render bootstrap home screen without error', (tester) async {
      // Arrange
      await tester.pumpWidget(
        const ProviderScope(child: ChatClientApp()),
      );

      // Act
      await tester.pumpAndSettle();

      // Assert
      expect(find.text('Chat & Video Call'), findsOneWidget);
      expect(find.text('Client workspace ready'), findsOneWidget);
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
