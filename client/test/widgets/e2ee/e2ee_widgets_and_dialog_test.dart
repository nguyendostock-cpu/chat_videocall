import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/e2ee/e2ee_gateway.dart';
import 'package:chat_client/pages/e2ee/safety_number_dialog.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/shared/ui/qr_matrix_painter.dart';
import 'package:chat_client/widgets/chat/message_bubble_list.dart';
import 'package:chat_client/widgets/e2ee/e2ee_badge.dart';
import 'package:chat_client/widgets/e2ee/e2ee_desync_message_card.dart';
import 'package:chat_client/widgets/e2ee/e2ee_key_change_banner.dart';
import 'package:chat_client/widgets/e2ee/safety_number_grid.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockE2eeGateway extends Mock implements E2eeGateway {}

const String _k60Digits = '148295031792841660247310528940415628071395428163093728164950';

void main() {
  group('Cluster 5 E2EE Widgets & SafetyNumberDialog (5 States + Dark QR + Zero Ciphertext)', () {
    testWidgets(
        'SafetyNumberViewPage renders 12x5 groups, #FFFFFF QR quiet zone, and match/mismatch',
        (tester) async {
      // Arrange
      final gateway = _MockE2eeGateway();
      final safety = SafetyNumberView(
        conversationId: 'c-1',
        peerUserId: 'u-minh',
        peerDisplayName: 'Minh Kỹ sư',
        peerUsername: 'minh',
        groups: SafetyNumberView.parse12Groups(_k60Digits),
        qrMatrix: QrMatrixView.deterministic(_k60Digits),
      );
      when(() => gateway.getConversationSecurity('c-1')).thenAnswer(
        (_) async => ConversationE2eeState(
          conversationId: 'c-1',
          enabled: true,
          safetyNumbers: <SafetyNumberView>[safety],
        ),
      );
      when(() => gateway.markSafetyNumberVerified(conversationId: 'c-1', peerUserId: 'u-minh'))
          .thenAnswer((_) async => safety.copyWith(trustStatus: E2eeTrustStatus.verified));

      // Mount in Dark Theme to verify QR always keeps #FFFFFF + 16dp quiet zone
      await tester.pumpWidget(
        ProviderScope(
          overrides: [e2eeGatewayProvider.overrideWithValue(gateway)],
          child: MaterialApp(
            theme: AppTheme.dark(),
            home: const SafetyNumberViewPage(conversationId: 'c-1'),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Assert: 12 groups of 5 digits rendered
      expect(find.byType(SafetyNumberGrid), findsOneWidget);
      expect(find.text('14829'), findsOneWidget);
      expect(find.text('64950'), findsOneWidget);

      // Assert: QR surface enforces #FFFFFF background & >= 16dp quiet zone in Dark Mode
      final qrDecorated = tester.widget<DecoratedBox>(
        find.descendant(of: find.byType(QrMatrixSurface), matching: find.byType(DecoratedBox)),
      );
      expect((qrDecorated.decoration as BoxDecoration).color, const Color(0xFFFFFFFF));
      final qrPadding = tester.widget<Padding>(
        find.descendant(of: find.byType(QrMatrixSurface), matching: find.byType(Padding)).first,
      );
      expect(qrPadding.padding, const EdgeInsets.all(16.0));

      // Act: Enter wrong code -> shows mismatch error
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.e2eeSafetyNumberScanCompare)));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), '00000' * 12);
      final compareBtn = find.text(L10nKeys.resolve(L10nKeys.e2eeSafetyNumberCompareAction));
      await tester.ensureVisible(compareBtn);
      await tester.tap(compareBtn);
      await tester.pumpAndSettle();
      expect(find.text(L10nKeys.resolve(L10nKeys.e2eeSafetyNumberMismatch)), findsOneWidget);

      // Act: Enter matching 60 digits -> verified
      await tester.enterText(find.byType(TextField), _k60Digits);
      await tester.ensureVisible(compareBtn);
      await tester.tap(compareBtn);
      await tester.pumpAndSettle();
      expect(find.text(L10nKeys.resolve(L10nKeys.e2eeSafetyNumberMatched)), findsOneWidget);
    });

    testWidgets('SafetyNumberViewPage handles Empty state when no peers synced yet',
        (tester) async {
      // Arrange
      final gateway = _MockE2eeGateway();
      when(() => gateway.getConversationSecurity('c-empty')).thenAnswer(
        (_) async => const ConversationE2eeState(conversationId: 'c-empty', enabled: true),
      );

      await tester.pumpWidget(
        ProviderScope(
          overrides: [e2eeGatewayProvider.overrideWithValue(gateway)],
          child: MaterialApp(
            theme: AppTheme.light(),
            home: const SafetyNumberViewPage(conversationId: 'c-empty'),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text(L10nKeys.resolve(L10nKeys.e2eeSafetyNumberWaitingMembers)), findsOneWidget);
    });

    testWidgets('E2eeKeyChangeBanner & E2eeDesyncMessageCard render with 0 raw ciphertext leakage',
        (tester) async {
      // Arrange
      var verifyTapped = false;
      var acceptTapped = false;
      String? retriedMsgId;
      const secretGarbage = 'RAW_BASE64_CIPHERTEXT_XYZ_NEVER_SHOW';

      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light(),
          home: Scaffold(
            body: Column(
              children: <Widget>[
                E2eeKeyChangeBanner(
                  notice: const E2eeKeyChangeNotice(
                    conversationId: 'c-1',
                    peerUserId: 'u-minh',
                    peerDisplayName: 'Minh',
                    peerUsername: 'minh',
                    detectedAtMs: 1700000000,
                  ),
                  onVerifySafetyNumber: () => verifyTapped = true,
                  onAcceptNewKey: () => acceptTapped = true,
                ),
                Expanded(
                  child: MessageBubbleList(
                    messages: const <MessageDto>[
                      MessageDto(
                        localRowId: 10,
                        serverMsgId: 'srv-desync-10',
                        conversationId: 'c-1',
                        senderId: 'u-minh',
                        bodyText: secretGarbage,
                        sendStatus: 'E2EE_DESYNC',
                        createdAtMs: 1700000100,
                      ),
                    ],
                    currentUserId: 'u-me',
                    highlightedRowId: null,
                    mediaExpiredIds: const <String>{},
                    hasMoreOlder: false,
                    isLoadingMore: false,
                    onLoadOlder: () {},
                    onRetryOutbox: (_) {},
                    onEditMessage: (_) {},
                    onRevokeMessage: (_) {},
                    onOpenMedia: (_) {},
                    desyncMessageIds: const <String>{'srv-desync-10'},
                    onRetryDesync: (id) => retriedMsgId = id,
                  ),
                ),
                const SframeStageChip(),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Assert: Key change buttons work and Desync hides 100% ciphertext
      expect(find.byType(E2eeDesyncMessageCard), findsOneWidget);
      expect(find.text(L10nKeys.resolve(L10nKeys.e2eeDesyncPlaceholder)), findsOneWidget);
      expect(find.textContaining(secretGarbage), findsNothing);
      expect(find.text(L10nKeys.resolve(L10nKeys.e2eeSframeBadgeLabel)), findsOneWidget);

      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.e2eeKeyChangeVerifyAction)));
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.e2eeKeyChangeAcceptAction)));
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.e2eeDesyncRetryAction)));
      expect(verifyTapped, isTrue);
      expect(acceptTapped, isTrue);
      expect(retriedMsgId, 'srv-desync-10');
    });
  });
}
