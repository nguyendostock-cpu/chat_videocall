import 'dart:async';

import 'package:chat_client/entities/session/auth_session_state.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_call_interface.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/widgets/safety/delete_account_dialog.dart';
import 'package:chat_client/widgets/safety/report_abuse_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

class _MockChatCallSdk extends Mock implements ChatCallSdk {}

void main() {
  late _MockChatCoreSdk coreSdk;
  late _MockChatCallSdk callSdk;
  late StreamController<CoreEvent> coreEvents;

  setUpAll(() {
    registerFallbackValue(const AbuseReportInputDto(reasonCode: 'SPAM'));
  });

  setUp(() {
    coreSdk = _MockChatCoreSdk();
    callSdk = _MockChatCallSdk();
    coreEvents = StreamController<CoreEvent>.broadcast();
    when(() => coreSdk.events).thenAnswer((_) => coreEvents.stream);
  });

  tearDown(() async {
    await coreEvents.close();
  });

  group('ReportAbuseDialog & SafetyController', () {
    testWidgets(
      'should submit abuse report and offer immediate block user action',
      (tester) async {
        // Arrange
        when(() => callSdk.reportAbuse(any())).thenAnswer((_) async => 'rep-1');
        when(() => coreSdk.blockUser('u-bad')).thenAnswer((_) async {});

        final container = ProviderContainer(
          overrides: [
            chatCoreSdkProvider.overrideWithValue(coreSdk),
            chatCallSdkProvider.overrideWithValue(callSdk),
          ],
        );
        addTearDown(container.dispose);

        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: MaterialApp(
              home: Scaffold(
                body: Builder(
                  builder: (context) => ReportAbuseDialog(
                    targetDisplayName: 'Bad Actor (@bad)',
                    onSubmitReport: (reason, details) async {
                      final id =
                          await container.read(safetyControllerProvider.notifier).submitReport(
                                reason: reason,
                                targetUserId: 'u-bad',
                                details: details,
                              );
                      return id != null ? null : 'Error';
                    },
                    onBlockUser: () => container
                        .read(safetyControllerProvider.notifier)
                        .blockReportedUser('u-bad'),
                  ),
                ),
              ),
            ),
          ),
        );

        // Act: enter description & submit report
        await tester.enterText(find.byType(TextField), 'Sending spam links');
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyReportSubmit)));
        await tester.pumpAndSettle();

        // Assert report submitted and "Chặn người dùng này" suggested immediately
        verify(() => callSdk.reportAbuse(any())).called(1);
        expect(find.text(L10nKeys.resolve(L10nKeys.safetyReportBlockUser)), findsOneWidget);

        // Act: tap "Chặn người dùng này"
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyReportBlockUser)));
        await tester.pumpAndSettle();

        // Assert user blocked
        verify(() => coreSdk.blockUser('u-bad')).called(1);
        expect(find.text(L10nKeys.resolve(L10nKeys.safetyReportBlockedDone)), findsOneWidget);
      },
    );
  });

  group('DeleteAccountDialog & session clearing invariant', () {
    testWidgets(
      'should keep session intact on failure and clear session only when server succeeds',
      (tester) async {
        // Arrange
        const initialSession = AuthSessionDto(
          user: UserProfileDto(id: 'u-1', username: 'alice', displayName: 'Alice'),
          deviceId: 'dev-1',
        );
        final container = ProviderContainer(
          overrides: [
            chatCoreSdkProvider.overrideWithValue(coreSdk),
            chatCallSdkProvider.overrideWithValue(callSdk),
            initialAuthSessionProvider.overrideWithValue(initialSession),
          ],
        );
        addTearDown(container.dispose);

        when(() => callSdk.deleteAccount(currentPassword: 'wrong-password')).thenThrow(
          const CoreError(
            code: CoreErrorCode.forbidden,
            isRetryable: false,
            userHintKey: L10nKeys.errorForbidden,
          ),
        );
        when(() => callSdk.deleteAccount(currentPassword: 'right-password'))
            .thenAnswer((_) async {});

        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: MaterialApp(
              home: Scaffold(
                body: DeleteAccountDialog(
                  onConfirmDelete: (password) async {
                    final ok = await container
                        .read(safetyControllerProvider.notifier)
                        .deleteAccount(password);
                    if (ok) return null;
                    return container.read(safetyControllerProvider).errorMessage;
                  },
                ),
              ),
            ),
          ),
        );

        // Act 1: empty password validation
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyDeleteConfirm)));
        await tester.pump();
        expect(
          find.text(L10nKeys.resolve(L10nKeys.safetyDeletePasswordRequired)),
          findsOneWidget,
        );

        // Act 2: wrong password -> server rejects -> session remains active
        await tester.enterText(find.byType(TextField), 'wrong-password');
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyDeleteConfirm)));
        await tester.pumpAndSettle();

        expect(container.read(authSessionProvider), isNotNull);
        expect(find.text(L10nKeys.resolve(L10nKeys.errorForbidden)), findsOneWidget);

        // Act 3: right password -> server returns OK -> session cleared
        await tester.enterText(find.byType(TextField), 'right-password');
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyDeleteConfirm)));
        await tester.pumpAndSettle();

        expect(container.read(authSessionProvider), isNull);
        verify(() => callSdk.deleteAccount(currentPassword: 'right-password')).called(1);
      },
    );
  });
}
