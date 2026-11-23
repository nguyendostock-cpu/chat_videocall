import 'dart:async';

import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/safety/safety_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/android_call_bridge.dart';
import 'package:chat_client/shared/platform/desktop_notification_bridge.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/widgets/platform/permission_health_wizard_card.dart';
import 'package:chat_client/widgets/safety/delete_account_dialog.dart';
import 'package:chat_client/widgets/safety/report_abuse_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../support/call_e2e_harness.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(registerCallFallbackValues);

  group('Phase 2 E2E: Store Safety (ReportAbuse + DeleteAccount)', () {
    testWidgets(
      'should report abuse, immediately block user, and enforce server-confirmed account deletion',
      (tester) async {
        // Arrange
        final coreSdk = MockChatCoreSdk();
        final callSdk = MockChatCallSdk();
        final events = StreamController<CoreEvent>.broadcast();
        addTearDown(events.close);
        when(() => coreSdk.events).thenAnswer((_) => events.stream);
        when(() => callSdk.reportAbuse(any())).thenAnswer((_) async => 'rep-e2e-42');
        when(() => coreSdk.blockUser('u-harasser')).thenAnswer((_) async {});
        when(() => callSdk.deleteAccount(currentPassword: 'bad-pw')).thenThrow(
          const CoreError(
            code: CoreErrorCode.forbidden,
            isRetryable: false,
            userHintKey: L10nKeys.errorForbidden,
          ),
        );
        when(() => callSdk.deleteAccount(currentPassword: 'correct-pw')).thenAnswer((_) async {});

        const initialSession = AuthSessionDto(
          user: UserProfileDto(id: 'u-me', username: 'alice', displayName: 'Alice'),
          deviceId: 'dev-1',
        );
        final container = ProviderContainer(
          overrides: <Override>[
            chatCoreSdkProvider.overrideWithValue(coreSdk),
            chatCallSdkProvider.overrideWithValue(callSdk),
            initialAuthSessionProvider.overrideWithValue(initialSession),
          ],
        );
        addTearDown(container.dispose);
        final sub = container.listen(sessionProvider, (_, __) {});
        addTearDown(sub.close);

        // Act 1: ReportAbuseDialog -> Submit -> Block User
        final safetyNotifier = container.read(safetyControllerProvider.notifier);
        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: MaterialApp(
              home: Scaffold(
                body: ReportAbuseDialog(
                  targetDisplayName: 'Harasser',
                  onSubmitReport: (reason, details) async {
                    final id = await safetyNotifier.submitReport(
                      reason: reason,
                      targetUserId: 'u-harasser',
                      details: details,
                    );
                    return id != null ? null : 'err';
                  },
                  onBlockUser: () => safetyNotifier.blockReportedUser('u-harasser'),
                ),
              ),
            ),
          ),
        );
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyReportSubmit)));
        await tester.pumpAndSettle();
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyReportBlockUser)));
        await tester.pumpAndSettle();

        // Assert 1
        verify(() => callSdk.reportAbuse(any())).called(1);
        verify(() => coreSdk.blockUser('u-harasser')).called(1);

        // Act 2: DeleteAccountDialog -> wrong password preserves session -> right password clears
        await tester.pumpWidget(
          UncontrolledProviderScope(
            container: container,
            child: MaterialApp(
              home: Scaffold(
                body: DeleteAccountDialog(
                  onConfirmDelete: (password) async {
                    final ok = await safetyNotifier.deleteAccount(password);
                    return ok ? null : container.read(safetyControllerProvider).errorMessage;
                  },
                ),
              ),
            ),
          ),
        );
        await tester.enterText(find.byType(TextField), 'bad-pw');
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyDeleteConfirm)));
        await tester.pumpAndSettle();
        expect(container.read(authSessionProvider), isNotNull);

        await tester.enterText(find.byType(TextField), 'correct-pw');
        await tester.tap(find.text(L10nKeys.resolve(L10nKeys.safetyDeleteConfirm)));
        await tester.pumpAndSettle();

        // Assert 2
        expect(container.read(authSessionProvider), isNull);
      },
    );
  });

  group('Phase 2 E2E: PermissionHealthWizardCard, platform_storage & Desktop Notifications', () {
    final messenger = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;

    testWidgets(
      'should wire Android 14+ PermissionHealthWizardCard, filesDir MethodChannel & Desktop notify',
      (tester) async {
        // Arrange platform channels
        const storageChannel = MethodChannel('chat.videocall/platform_storage');
        const androidChannel = MethodChannel('chat.videocall/android_call');
        const desktopChannel = MethodChannel('chat.videocall/desktop_notify');
        final androidInvoked = <String>[];
        final desktopInvoked = <String>[];

        messenger.setMockMethodCallHandler(storageChannel, (call) async {
          if (call.method == 'getAppFilesDir') {
            return '/data/user/0/com.example.chat/files';
          }
          return null;
        });
        messenger.setMockMethodCallHandler(androidChannel, (call) async {
          androidInvoked.add(call.method);
          return switch (call.method) {
            'hasNotificationPermission' => true,
            'canUseFullScreenIntent' => false,
            'isIgnoringBatteryOptimizations' => false,
            _ => null,
          };
        });
        messenger.setMockMethodCallHandler(desktopChannel, (call) async {
          desktopInvoked.add(call.method);
          return null;
        });
        addTearDown(() {
          messenger.setMockMethodCallHandler(storageChannel, null);
          messenger.setMockMethodCallHandler(androidChannel, null);
          messenger.setMockMethodCallHandler(desktopChannel, null);
        });

        // Act 1: Resolve Android private filesDir
        final paths = await resolveAppStoragePaths(
          platformOverride: ClientPlatform.android,
          ensureDirectoriesExist: false,
        );
        expect(paths.dbDirPath, '/data/user/0/com.example.chat/files/chat_videocall/db');

        // Act 2: Query Android 14+ permission health & drive PermissionHealthWizardCard
        final androidBridge = AndroidCallBridge(isAndroidOverride: true);
        addTearDown(androidBridge.dispose);
        final health = await androidBridge.checkPermissionHealth();
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: PermissionHealthWizardCard(
                health: health,
                onOpenNotificationSettings: () =>
                    unawaited(androidBridge.openNotificationSettings()),
                onOpenFullScreenIntentSettings: () =>
                    unawaited(androidBridge.openFullScreenIntentSettings()),
                onOpenBatterySettings: () => unawaited(androidBridge.openBatterySettings()),
                onRefresh: () {},
              ),
            ),
          ),
        );
        final openBtns = find.text(L10nKeys.resolve(L10nKeys.permissionWizardOpenSettings));
        expect(openBtns, findsNWidgets(2));
        await tester.tap(openBtns.at(0));
        await tester.tap(openBtns.at(1));
        await tester.pumpAndSettle();
        expect(
          androidInvoked,
          containsAll(<String>[
            'hasNotificationPermission',
            'openFullScreenIntentSettings',
            'openBatterySettings',
          ]),
        );

        // Act 3: Desktop incoming call notification respects DND & fires when allowed
        final desktopBridge = DesktopNotificationBridge();
        addTearDown(desktopBridge.dispose);
        final suppressed = await desktopBridge.notifyIncomingCall(
          callId: 'call-desk-1',
          conversationId: 'conv-1',
          callerName: 'Alice',
          hasVideo: true,
          activeConversationId: 'conv-1',
          isAppForeground: true,
          isDndEnabled: true,
        );
        final shown = await desktopBridge.notifyIncomingCall(
          callId: 'call-desk-2',
          conversationId: 'conv-2',
          callerName: 'Alice',
          hasVideo: false,
          activeConversationId: 'conv-1',
          isAppForeground: true,
          isDndEnabled: false,
        );

        // Assert 3
        expect(suppressed, isFalse);
        expect(shown, isTrue);
        expect(desktopInvoked, <String>['showIncomingCallNotification']);
      },
    );
  });
}
