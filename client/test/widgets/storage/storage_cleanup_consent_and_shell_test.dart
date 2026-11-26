import 'dart:async';

import 'package:chat_client/app/app_theme_shell.dart';
import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/pages/storage/storage_security_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/call/active_call_return_bar.dart';
import 'package:chat_client/widgets/storage/low_storage_banner.dart';
import 'package:chat_client/widgets/storage/storage_cleanup_consent_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockStorageBackupGateway extends Mock implements StorageBackupGateway {}

class _FakeActiveCallCtrl extends CallController {
  _FakeActiveCallCtrl(this._initial);
  final CallSessionView _initial;

  @override
  CallSessionView build() => _initial;
}

class _StaticStoragePressureCtrl extends StoragePressureController {
  _StaticStoragePressureCtrl(this._initial);
  final StorageHealthState _initial;

  @override
  StorageHealthState build() => _initial;
}

const AuthSessionDto _testSession = AuthSessionDto(
  user: UserProfileDto(id: 'u-me', username: 'me', displayName: 'Minh'),
  deviceId: 'dev-1',
);

StorageHealthState _sampleHealth({
  int freeBytes = 32 * 1024 * 1024,
  StorageAlertLevel alertLevel = StorageAlertLevel.critical,
  String probeSource = 'HOST_NATIVE',
}) {
  return StorageHealthState(
    freeBytes: freeBytes,
    reclaimableMediaBytes: 40 * 1024 * 1024,
    alertLevel: alertLevel,
    probeSource: probeSource,
    breakdown: StorageBreakdown(
      availableBytes: freeBytes,
      probeSource: probeSource,
      alertLevel: alertLevel,
      sqliteDbBytes: 12 * 1024 * 1024,
      sqliteWalBytes: 2 * 1024 * 1024,
      sqliteShmBytes: 32 * 1024,
      sqliteKeymetaBytes: 128,
      sqliteReclaimableBytes: 4 * 1024 * 1024,
      imagesBytes: 15 * 1024 * 1024,
      videosBytes: 25 * 1024 * 1024,
      audioBytes: 0,
      documentsBytes: 0,
      thumbnailsBytes: 2 * 1024 * 1024,
      orphansAndTempBytes: 4 * 1024 * 1024,
      recoverableUnder14dBytes: 30 * 1024 * 1024,
      localOnlyOver14dBytes: 10 * 1024 * 1024,
      totalAppBytes: 60 * 1024 * 1024,
      mediaCacheQuotaBytes: 500 * 1024 * 1024,
      cleanupMode: StorageCleanupMode.askBeforeFree,
      perConversation: const <ConversationStorageUsage>[],
    ),
  );
}

void main() {
  group('StorageCleanupConsentDialog (S-Phase 1 Consent-First)', () {
    testWidgets('defaults #3 (>=14d) unchecked, disables confirm on empty, requires layer-2 ack',
        (tester) async {
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      StorageCleanupPlan? submitted;
      var backupTapped = false;

      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light(),
          home: Scaffold(
            body: Builder(
              builder: (context) => ElevatedButton(
                onPressed: () async {
                  submitted = await showStorageCleanupConsentDialog(
                    context: context,
                    health: _sampleHealth(probeSource: 'FALLBACK'),
                    onOpenBackupBeforeCleanup: () => backupTapped = true,
                  );
                },
                child: const Text('OpenConsent'),
              ),
            ),
          ),
        ),
      );

      await tester.tap(find.text('OpenConsent'));
      await tester.pumpAndSettle();

      // Default selections: #1, #2, #4 checked; #3 (>= 14d) strictly UNCHECKED.
      expect(tester.widget<CheckboxListTile>(find.byKey(kCleanupTempCheckboxKey)).value, isTrue);
      expect(
        tester.widget<CheckboxListTile>(find.byKey(kCleanupRecoverableCheckboxKey)).value,
        isTrue,
      );
      expect(
        tester.widget<CheckboxListTile>(find.byKey(kCleanupLocalOnlyCheckboxKey)).value,
        isFalse,
      );
      expect(tester.widget<CheckboxListTile>(find.byKey(kCleanupSqliteCheckboxKey)).value, isTrue);
      expect(find.textContaining('Cảnh báo: Xóa là mất vĩnh viễn!'), findsOneWidget);
      expect(find.textContaining('Sẽ giải phóng ~40.0 MB'), findsOneWidget);
      expect(
        find.text(L10nKeys.resolve(L10nStorageMessages.probeFallbackNotice)),
        findsOneWidget,
      );

      // Uncheck #1, #2, #4 -> confirm button MUST be disabled.
      await tester.tap(find.byKey(kCleanupTempCheckboxKey));
      await tester.tap(find.byKey(kCleanupRecoverableCheckboxKey));
      await tester.tap(find.byKey(kCleanupSqliteCheckboxKey));
      await tester.pump();
      expect(
        tester.widget<FilledButton>(find.byKey(kCleanupConfirmButtonKey)).onPressed,
        isNull,
      );

      // Check #3 (>= 14d) -> confirm opens layer-2 destructive confirmation dialog.
      await tester.tap(find.byKey(kCleanupLocalOnlyCheckboxKey));
      await tester.pump();
      expect(find.textContaining('Sẽ giải phóng ~10.0 MB'), findsOneWidget);

      await tester.ensureVisible(find.byKey(kCleanupConfirmButtonKey));
      await tester.tap(find.byKey(kCleanupConfirmButtonKey));
      await tester.pumpAndSettle();
      expect(
        find.text(L10nKeys.resolve(L10nStorageMessages.cleanupDestructiveTitle)),
        findsOneWidget,
      );

      // Cancel layer-2 -> stays inside consent dialog with no submission.
      await tester.tap(find.text(L10nKeys.resolve(L10nKeys.callActionCancel)).last);
      await tester.pumpAndSettle();
      expect(submitted, isNull);

      // Confirm layer-2 -> submits plan with explicitPermanentLossAck = true.
      await tester.ensureVisible(find.byKey(kCleanupConfirmButtonKey));
      await tester.tap(find.byKey(kCleanupConfirmButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.text(L10nKeys.resolve(L10nStorageMessages.cleanupDestructiveConfirm)));
      await tester.pumpAndSettle();
      expect(submitted?.cleanLocalOnlyMediaOver14d, isTrue);
      expect(submitted?.explicitPermanentLossAck, isTrue);

      // Re-open and tap "Sao lưu trước" -> invokes callback without submitting cleanup.
      submitted = null;
      await tester.tap(find.text('OpenConsent'));
      await tester.pumpAndSettle();
      await tester.ensureVisible(find.byKey(kCleanupBackupFirstButtonKey));
      await tester.tap(find.byKey(kCleanupBackupFirstButtonKey));
      await tester.pumpAndSettle();
      expect(backupTapped, isTrue);
      expect(submitted, isNull);
    });

    testWidgets('mounts as BottomSheet on compact 390x844 mobile viewport without overflow',
        (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      await tester.pumpWidget(
        MaterialApp(
          theme: AppTheme.light(),
          home: Scaffold(
            body: Builder(
              builder: (context) => ElevatedButton(
                onPressed: () => unawaited(
                  showStorageCleanupConsentDialog(
                    context: context,
                    health: _sampleHealth(),
                    locale: L10nKeys.localeEn,
                  ),
                ),
                child: const Text('OpenMobileSheet'),
              ),
            ),
          ),
        ),
      );

      await tester.tap(find.text('OpenMobileSheet'));
      await tester.pumpAndSettle();
      expect(find.byType(BottomSheet), findsOneWidget);
      expect(
        find.text(L10nKeys.resolve(L10nStorageMessages.cleanupDialogTitle, locale: 'en')),
        findsOneWidget,
      );
      expect(tester.takeException(), isNull);
    });
  });

  group('AppThemeShell 3-tier banner, anti-stacking & call coexistence (HRK-W51-05, LOW-W51-02)',
      () {
    testWidgets('renders single banner on mobile 390px + StorageSecurityPage and syncs EN locale',
        (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      final backupGateway = _MockStorageBackupGateway();
      when(backupGateway.getEncryptedDbStatus).thenAnswer((_) async => const EncryptedDbState());

      await tester.pumpWidget(
        ProviderScope(
          overrides: <Override>[
            initialAuthSessionProvider.overrideWithValue(_testSession),
            storageBackupGatewayProvider.overrideWithValue(backupGateway),
            storagePressureControllerProvider.overrideWith(
              () => _StaticStoragePressureCtrl(_sampleHealth()),
            ),
          ],
          child: MaterialApp(
            locale: const Locale('en'),
            theme: AppTheme.light(),
            home: const AppThemeShell(
              currentPath: '/storage-security',
              child: StorageSecurityPage(locale: L10nKeys.localeEn),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Anti-stacking: AppThemeShell hosts the single banner; StorageSecurityPage skips duplicate.
      expect(find.byType(LowStorageBanner), findsOneWidget);
      expect(
        find.text(L10nKeys.resolve(L10nStorageMessages.alertActionChooseItems, locale: 'en')),
        findsOneWidget,
      );
      expect(tester.takeException(), isNull);
    });

    testWidgets('hides Tier-2 warning during ActiveCallReturnBar and compacts Tier-3 critical',
        (tester) async {
      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.reset);

      const activeCall = CallSessionView(
        callId: 'call-1',
        conversationId: 'c-1',
        peerUserId: 'u-peer',
        peerDisplayName: 'Lan',
        mediaKind: CallMediaKind.audio,
        isIncoming: false,
        phase: CallUiPhase.active,
        controls: CallMediaControlsState(),
      );

      // Tier-2 warning (< 200 MB) MUST be hidden while ActiveCallReturnBar is shown.
      await tester.pumpWidget(
        ProviderScope(
          key: const ValueKey<String>('call-warn'),
          overrides: <Override>[
            initialAuthSessionProvider.overrideWithValue(_testSession),
            callControllerProvider.overrideWith(() => _FakeActiveCallCtrl(activeCall)),
            storagePressureControllerProvider.overrideWith(
              () => _StaticStoragePressureCtrl(
                _sampleHealth(
                  freeBytes: 150 * 1024 * 1024,
                  alertLevel: StorageAlertLevel.warning,
                ),
              ),
            ),
          ],
          child: MaterialApp(
            theme: AppTheme.light(),
            home: const AppThemeShell(
              currentPath: '/home',
              child: Scaffold(body: Center(child: Text('Home'))),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(ActiveCallReturnBar), findsOneWidget);
      expect(find.byType(LowStorageBanner), findsNothing);

      // Tier-3 critical (< 50 MB) stays visible in compactMode directly below ActiveCallReturnBar.
      await tester.pumpWidget(
        ProviderScope(
          key: const ValueKey<String>('call-crit'),
          overrides: <Override>[
            initialAuthSessionProvider.overrideWithValue(_testSession),
            callControllerProvider.overrideWith(() => _FakeActiveCallCtrl(activeCall)),
            storagePressureControllerProvider.overrideWith(
              () => _StaticStoragePressureCtrl(_sampleHealth()),
            ),
          ],
          child: MaterialApp(
            theme: AppTheme.light(),
            home: const AppThemeShell(
              currentPath: '/home',
              child: Scaffold(body: Center(child: Text('Home'))),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(ActiveCallReturnBar), findsOneWidget);
      final banner = tester.widget<LowStorageBanner>(find.byType(LowStorageBanner));
      expect(banner.compactMode, isTrue);
      expect(tester.takeException(), isNull);
    });
  });
}
