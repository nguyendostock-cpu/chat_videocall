import 'dart:async';
import 'dart:io';

import 'package:chat_client/app/app_lifecycle_observer.dart';
import 'package:chat_client/entities/call/call_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/entities/storage/storage_management_gateway.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/storage/sqlite_auto_idle_scheduler.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/pages/settings/settings_page.dart';
import 'package:chat_client/pages/storage/storage_management_page.dart';
import 'package:chat_client/pages/storage/storage_security_page.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_theme.dart';
import 'package:chat_client/widgets/storage/low_storage_banner.dart';
import 'package:chat_client/widgets/storage/storage_breakdown_card.dart';
import 'package:chat_client/widgets/storage/storage_cleanup_consent_dialog.dart';
import 'package:chat_client/widgets/storage/storage_policy_card.dart';
import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:go_router/go_router.dart';
import 'package:mocktail/mocktail.dart';

class _MockChatCoreSdk extends Mock implements ChatCoreSdk {}

class _MockStorageBackupGateway extends Mock implements StorageBackupGateway {}

class _MockStorageManagementGateway extends Mock implements StorageManagementGateway {}

class _TestViMaterialDelegate extends LocalizationsDelegate<MaterialLocalizations> {
  const _TestViMaterialDelegate();

  @override
  bool isSupported(Locale locale) => true;

  @override
  Future<MaterialLocalizations> load(Locale locale) =>
      DefaultMaterialLocalizations.load(const Locale('en', 'US'));

  @override
  bool shouldReload(_TestViMaterialDelegate old) => false;
}

class _ControllableCallCtrl extends CallController {
  _ControllableCallCtrl(this._initial);
  final CallSessionView _initial;

  @override
  CallSessionView build() => _initial;

  void setView(CallSessionView next) => state = next;
}

class _ControllableGroupCallCtrl extends GroupCallController {
  _ControllableGroupCallCtrl(this._initial);
  final GroupCallSessionState _initial;

  @override
  GroupCallSessionState build() => _initial;

  void setGroupState(GroupCallSessionState next) => state = next;
}

const AuthSessionDto _testSession = AuthSessionDto(
  user: UserProfileDto(id: 'u-me', username: 'me', displayName: 'Minh'),
  deviceId: 'dev-1',
);

StorageBreakdown _sampleBreakdown({
  String probeSource = 'HOST_NATIVE',
  StorageCleanupMode cleanupMode = StorageCleanupMode.askBeforeFree,
  int quotaBytes = kMediaQuota500Mb,
}) {
  return StorageBreakdown(
    availableBytes: 180 * 1024 * 1024,
    probeSource: probeSource,
    alertLevel: StorageAlertLevel.warning,
    sqliteDbBytes: 10 * 1024 * 1024,
    sqliteWalBytes: 2 * 1024 * 1024,
    sqliteShmBytes: 32 * 1024,
    sqliteKeymetaBytes: 128,
    sqliteReclaimableBytes: 4 * 1024 * 1024,
    imagesBytes: 18 * 1024 * 1024,
    videosBytes: 26 * 1024 * 1024,
    audioBytes: 3 * 1024 * 1024,
    documentsBytes: 5 * 1024 * 1024,
    thumbnailsBytes: 2 * 1024 * 1024,
    orphansAndTempBytes: 6 * 1024 * 1024,
    recoverableUnder14dBytes: 36 * 1024 * 1024,
    localOnlyOver14dBytes: 16 * 1024 * 1024,
    totalAppBytes: 72 * 1024 * 1024,
    mediaCacheQuotaBytes: quotaBytes,
    cleanupMode: cleanupMode,
    perConversation: const <ConversationStorageUsage>[
      ConversationStorageUsage(
        conversationId: 'room-design',
        title: 'Design Team',
        totalBytes: 42 * 1024 * 1024,
        recoverableUnder14dBytes: 30 * 1024 * 1024,
        localOnlyOver14dBytes: 12 * 1024 * 1024,
        itemCount: 15,
      ),
      ConversationStorageUsage(
        conversationId: 'room-uuid',
        title: '550e8400-e29b-41d4-a716-446655440000',
        totalBytes: 10 * 1024 * 1024,
        recoverableUnder14dBytes: 6 * 1024 * 1024,
        localOnlyOver14dBytes: 4 * 1024 * 1024,
        itemCount: 3,
      ),
    ],
  );
}

void main() {
  setUpAll(() {
    registerFallbackValue(const StorageCleanupPlan());
    registerFallbackValue(const StoragePolicy());
    registerFallbackValue(AppLifecyclePhase.foreground);
  });

  group('StorageManagementPage Dashboard, Policy & Per-Room Cleanup (S-Phase 2)', () {
    late _MockStorageBackupGateway backupGateway;
    late _MockStorageManagementGateway managementGateway;

    setUp(() {
      backupGateway = _MockStorageBackupGateway();
      managementGateway = _MockStorageManagementGateway();

      when(backupGateway.getEncryptedDbStatus).thenAnswer((_) async => const EncryptedDbState());
      when(backupGateway.getStorageHealth).thenAnswer(
        (_) async => const StorageHealthState(
          freeBytes: 180 * 1024 * 1024,
          reclaimableMediaBytes: 44 * 1024 * 1024,
        ),
      );
      when(() => managementGateway.reportHostAvailableDiskBytes(any())).thenAnswer(
        (_) async => const StorageHealthState(freeBytes: 180 * 1024 * 1024),
      );
      when(
        () => managementGateway.inspectStorageBreakdown(
          hostAvailableBytes: any(named: 'hostAvailableBytes'),
          stagingDirPath: any(named: 'stagingDirPath'),
        ),
      ).thenAnswer((_) async => _sampleBreakdown(probeSource: 'FALLBACK'));
      when(() => managementGateway.setStoragePolicy(any())).thenAnswer(
        (invocation) async => invocation.positionalArguments.first as StoragePolicy,
      );
      when(() => managementGateway.executeStorageCleanup(any())).thenAnswer(
        (_) async => const StorageCleanupResult(
          freedOrphansBytes: 0,
          freedRecoverableMediaBytes: 30 * 1024 * 1024,
          freedLocalOnlyMediaBytes: 0,
          sqliteReclaimedBytes: 4 * 1024 * 1024,
          totalFreedBytes: 34 * 1024 * 1024,
          evictedEntries: 10,
        ),
      );
    });

    for (final size in const <Size>[Size(390, 844), Size(1280, 800)]) {
      testWidgets(
        'renders stacked bar, policy controls, per-room cleanup & SQLite optimize at '
        '${size.width.toInt()}x${size.height.toInt()}',
        (tester) async {
          tester.view.physicalSize = size;
          tester.view.devicePixelRatio = 1.0;
          addTearDown(tester.view.reset);

          await tester.pumpWidget(
            ProviderScope(
              overrides: <Override>[
                storageBackupGatewayProvider.overrideWithValue(backupGateway),
                storageManagementGatewayProvider.overrideWithValue(managementGateway),
                nativeAvailableDiskBytesProbeProvider.overrideWithValue(
                  ({String? path}) async => 180 * 1024 * 1024,
                ),
                mediaStagingDirPathResolverProvider.overrideWithValue(() async => '/tmp/staging'),
              ],
              child: MaterialApp(
                theme: AppTheme.light(),
                home: const StorageManagementPage(locale: L10nKeys.localeVi),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // Assert Breakdown card (stacked bar + tabular legend + 14d TTL badges + probeSource)
          expect(find.byKey(kStorageBreakdownBarKey), findsOneWidget);
          expect(find.byKey(kStorageProbeSourceKey), findsOneWidget);
          expect(find.textContaining('FALLBACK'), findsOneWidget);
          expect(find.textContaining(formatFileSize(36 * 1024 * 1024)), findsAtLeastNWidgets(1));
          expect(find.textContaining(formatFileSize(16 * 1024 * 1024)), findsAtLeastNWidgets(1));

          // Assert Policy card (250 MB..2 GB + Switch.adaptive default OFF)
          expect(find.text('250 MB'), findsOneWidget);
          expect(find.text('500 MB'), findsOneWidget);
          expect(find.text('1 GB'), findsOneWidget);
          expect(find.text('2 GB'), findsOneWidget);
          final autoSwitch = tester.widget<Switch>(find.byKey(kStorageAutoCleanSwitchKey));
          expect(autoSwitch.value, isFalse);

          // Change quota to 1 GB & opt-in auto clean
          await tester.ensureVisible(find.text('1 GB'));
          await tester.tap(find.text('1 GB'));
          await tester.pumpAndSettle();
          await tester.ensureVisible(find.byKey(kStorageAutoCleanSwitchKey));
          await tester.tap(find.byKey(kStorageAutoCleanSwitchKey));
          await tester.pumpAndSettle();

          final capturedPolicies =
              verify(() => managementGateway.setStoragePolicy(captureAny())).captured;
          expect(capturedPolicies, hasLength(2));
          final latestPolicy = capturedPolicies.last as StoragePolicy;
          expect(latestPolicy.mediaCacheQuotaBytes, kMediaQuota1Gb);
          expect(latestPolicy.cleanupMode, StorageCleanupMode.autoCleanRecoverableUnder14d);

          // Assert per-room list sanitizes UUID room title and opens ConsentDialog with filter
          expect(find.text('Design Team'), findsOneWidget);
          expect(find.text('550e8400-e29b-41d4-a716-446655440000'), findsNothing);
          final roomBtn = find.byKey(const Key('storage_clean_room_room-design'));
          await tester.ensureVisible(roomBtn);
          await tester.tap(roomBtn);
          await tester.pumpAndSettle();

          expect(find.byType(StorageCleanupConsentDialog), findsOneWidget);
          await tester.ensureVisible(find.byKey(kCleanupConfirmButtonKey));
          await tester.tap(find.byKey(kCleanupConfirmButtonKey));
          await tester.pumpAndSettle();

          final roomPlan = verify(() => managementGateway.executeStorageCleanup(captureAny()))
              .captured
              .last as StorageCleanupPlan;
          expect(roomPlan.conversationIdFilter, 'room-design');

          // Assert SQLite-only optimization button
          await tester.ensureVisible(find.byKey(kStorageOptimizeSqliteButtonKey));
          await tester.tap(find.byKey(kStorageOptimizeSqliteButtonKey));
          await tester.pumpAndSettle();

          final sqlitePlan = verify(() => managementGateway.executeStorageCleanup(captureAny()))
              .captured
              .last as StorageCleanupPlan;
          expect(sqlitePlan.optimizeSqliteInPlace, isTrue);
          expect(sqlitePlan.cleanOrphansAndTemp, isFalse);
          expect(sqlitePlan.cleanRecoverableMediaUnder14d, isFalse);
          expect(tester.takeException(), isNull);
        },
      );
    }

    testWidgets('wires entry points from SettingsPage, StorageSecurityPage & LowStorageBanner',
        (tester) async {
      final router = GoRouter(
        initialLocation: '/hub',
        routes: <RouteBase>[
          GoRoute(
            path: '/hub',
            builder: (_, __) => Scaffold(
              body: Column(
                children: <Widget>[
                  LowStorageBanner(
                    health: const StorageHealthState(
                      freeBytes: 30 * 1024 * 1024,
                      reclaimableMediaBytes: 10 * 1024 * 1024,
                    ),
                    onQuickClearMediaCache: () {},
                  ),
                  const Expanded(child: SettingsPage()),
                ],
              ),
            ),
          ),
          GoRoute(
            path: AppRoutes.storageSecurity,
            builder: (_, __) => const StorageSecurityPage(),
          ),
          GoRoute(
            path: AppRoutes.storageManagement,
            builder: (_, __) => const StorageManagementPage(),
          ),
        ],
      );
      addTearDown(router.dispose);

      await tester.pumpWidget(
        ProviderScope(
          overrides: <Override>[
            storageBackupGatewayProvider.overrideWithValue(backupGateway),
            storageManagementGatewayProvider.overrideWithValue(managementGateway),
          ],
          child: MaterialApp.router(
            theme: AppTheme.light(),
            routerConfig: router,
            builder: (context, child) => Localizations.override(
              context: context,
              locale: const Locale('vi'),
              delegates: const <LocalizationsDelegate<dynamic>>[_TestViMaterialDelegate()],
              child: child ?? const SizedBox.shrink(),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // 1. Entry from LowStorageBanner
      await tester.tap(find.text(L10nKeys.resolve(L10nStorageMessages.dashboardNavShort)));
      await tester.pumpAndSettle();
      expect(find.byType(StorageManagementPage), findsOneWidget);
      router.pop();
      await tester.pumpAndSettle();

      // 2. Entry from SettingsPage
      final settingsTile = find.text(L10nKeys.resolve(L10nStorageMessages.dashboardTitle));
      await tester.ensureVisible(settingsTile);
      await tester.tap(settingsTile);
      await tester.pumpAndSettle();
      expect(find.byType(StorageManagementPage), findsOneWidget);
      router.pop();
      await tester.pumpAndSettle();

      // 3. Entry from StorageSecurityPage
      unawaited(router.push(AppRoutes.storageSecurity));
      await tester.pumpAndSettle();
      final secTile = find.text(L10nKeys.resolve(L10nStorageMessages.dashboardTitle));
      await tester.ensureVisible(secTile);
      await tester.tap(secTile);
      await tester.pumpAndSettle();
      expect(find.byType(StorageManagementPage), findsOneWidget);
    });

    testWidgets(
        'renders StorageManagementPage in English with 0 Vietnamese text under Locale("en")',
        (tester) async {
      final viPattern = RegExp(r'[\u00C0-\u024F\u1E00-\u1EFF]');
      await tester.pumpWidget(
        ProviderScope(
          overrides: <Override>[
            storageBackupGatewayProvider.overrideWithValue(backupGateway),
            storageManagementGatewayProvider.overrideWithValue(managementGateway),
            nativeAvailableDiskBytesProbeProvider.overrideWithValue(
              ({String? path}) async => 180 * 1024 * 1024,
            ),
            mediaStagingDirPathResolverProvider.overrideWithValue(() async => '/tmp/staging'),
          ],
          child: MaterialApp(
            locale: const Locale('en'),
            theme: AppTheme.light(),
            home: const StorageManagementPage(),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(
        find.text(L10nKeys.resolve(L10nStorageMessages.dashboardTitle, locale: L10nKeys.localeEn)),
        findsOneWidget,
      );
      expect(find.text('Conversation'), findsOneWidget);
      for (final t in tester.widgetList<Text>(find.byType(Text))) {
        final value = t.data ?? '';
        expect(viPattern.hasMatch(value), isFalse, reason: 'Unexpected VI in EN UI: "$value"');
      }

      // Open consent dialog under EN and verify zero stuck Vietnamese strings
      final roomBtn = find.byKey(const Key('storage_clean_room_room-uuid'));
      await tester.ensureVisible(roomBtn);
      await tester.tap(roomBtn);
      await tester.pumpAndSettle();
      for (final t in tester.widgetList<Text>(find.byType(Text))) {
        final value = t.data ?? '';
        expect(viPattern.hasMatch(value), isFalse, reason: 'Unexpected VI in EN dialog: "$value"');
      }
      expect(tester.takeException(), isNull);
    });
  });

  group('SqliteAutoIdleScheduler & AppLifecycleObserver (6h Cooldown, Call Pause, Clean Dispose)',
      () {
    test('enforces 6h cooldown and cancels immediately when 1-1 or SFU call becomes active',
        () async {
      final sdk = _MockChatCoreSdk();
      var now = DateTime.utc(2026, 11, 27, 8);
      when(sdk.runIdleMaintenance).thenAnswer(
        (_) async => const MaintenanceReportDto(reclaimedBytes: 2048, walCheckpointed: true),
      );

      final callCtrl = _ControllableCallCtrl(CallSessionView.idle());
      final groupCtrl = _ControllableGroupCallCtrl(GroupCallSessionState.idle());
      final container = ProviderContainer(
        overrides: <Override>[
          chatCoreSdkProvider.overrideWithValue(sdk),
          sqliteAutoIdleClockProvider.overrideWithValue(() => now),
          sqliteAutoIdleDelayProvider.overrideWithValue(const Duration(milliseconds: 20)),
          callControllerProvider.overrideWith(() => callCtrl),
          groupCallControllerProvider.overrideWith(() => groupCtrl),
        ],
      );
      addTearDown(container.dispose);

      final sub = container.listen(sqliteAutoIdleSchedulerProvider, (_, __) {});
      addTearDown(sub.close);
      final scheduler = container.read(sqliteAutoIdleSchedulerProvider.notifier);

      // 1. Background transition schedules and executes once
      scheduler.onLifecycleChanged(AppLifecyclePhase.background);
      expect(container.read(sqliteAutoIdleSchedulerProvider).hasPendingTimer, isTrue);
      await Future<void>.delayed(const Duration(milliseconds: 45));
      verify(sdk.runIdleMaintenance).called(1);
      expect(container.read(sqliteAutoIdleSchedulerProvider).hasPendingTimer, isFalse);

      // 2. Within < 6h cooldown -> does NOT schedule or execute
      now = now.add(const Duration(hours: 5, minutes: 59));
      scheduler.onLifecycleChanged(AppLifecyclePhase.foreground);
      scheduler.onLifecycleChanged(AppLifecyclePhase.background);
      expect(container.read(sqliteAutoIdleSchedulerProvider).hasPendingTimer, isFalse);
      await Future<void>.delayed(const Duration(milliseconds: 45));
      verifyNoMoreInteractions(sdk);

      // 3. Past >= 6h cooldown, but active 1-1 call cancels pending timer immediately
      now = now.add(const Duration(minutes: 2));
      scheduler.onLifecycleChanged(AppLifecyclePhase.foreground);
      scheduler.onLifecycleChanged(AppLifecyclePhase.background);
      expect(container.read(sqliteAutoIdleSchedulerProvider).hasPendingTimer, isTrue);
      scheduler.setActiveCall(true);
      expect(container.read(sqliteAutoIdleSchedulerProvider).hasPendingTimer, isFalse);
      await Future<void>.delayed(const Duration(milliseconds: 45));
      verifyNoMoreInteractions(sdk);

      // 4. Call ends -> background schedules and runs again
      scheduler.setActiveCall(false);
      scheduler.onLifecycleChanged(AppLifecyclePhase.background);
      await Future<void>.delayed(const Duration(milliseconds: 45));
      verify(sdk.runIdleMaintenance).called(1);
    });

    testWidgets(
      'AppLifecycleObserver cancels timer on active 1-1/SFU call and disposes with 0 pending timers',
      (tester) async {
        final sdk = _MockChatCoreSdk();
        final events = StreamController<CoreEvent>.broadcast();
        final connectivity = StreamController<List<ConnectivityResult>>.broadcast();
        addTearDown(events.close);
        addTearDown(connectivity.close);

        when(() => sdk.events).thenAnswer((_) => events.stream);
        when(() => sdk.onAppLifecycleChanged(any())).thenAnswer((_) async {});
        when(sdk.runIdleMaintenance).thenAnswer(
          (_) async => const MaintenanceReportDto(reclaimedBytes: 1024, walCheckpointed: true),
        );

        final callCtrl = _ControllableCallCtrl(CallSessionView.idle());
        final groupCtrl = _ControllableGroupCallCtrl(GroupCallSessionState.idle());

        await tester.pumpWidget(
          ProviderScope(
            overrides: <Override>[
              chatCoreSdkProvider.overrideWithValue(sdk),
              initialAuthSessionProvider.overrideWithValue(_testSession),
              connectivityStreamProvider.overrideWith((_) => connectivity.stream),
              sqliteAutoIdleDelayProvider.overrideWithValue(const Duration(minutes: 5)),
              callControllerProvider.overrideWith(() => callCtrl),
              groupCallControllerProvider.overrideWith(() => groupCtrl),
            ],
            child: const MaterialApp(
              home: AppLifecycleObserver(child: Scaffold(body: Text('Root'))),
            ),
          ),
        );

        final container = ProviderScope.containerOf(tester.element(find.text('Root')));

        // Background arms timer
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
        await tester.pump();
        expect(container.read(sqliteAutoIdleSchedulerProvider).hasPendingTimer, isTrue);

        // Active SFU group call immediately cancels timer
        groupCtrl.setGroupState(
          const GroupCallSessionState(
            callId: 'c1',
            roomId: 'r1',
            conversationId: 'g1',
            roomTitle: 'Room',
            phase: GroupCallPhase.active,
            localControls: CallMediaControlsState(),
          ),
        );
        await tester.pump();
        expect(container.read(sqliteAutoIdleSchedulerProvider).hasPendingTimer, isFalse);

        // End SFU call & re-arm in background, then unmount -> 0 pending timers left!
        groupCtrl.setGroupState(GroupCallSessionState.idle());
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
        await tester.pump();
        tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
        await tester.pump();
        expect(container.read(sqliteAutoIdleSchedulerProvider).hasPendingTimer, isTrue);

        await tester.pumpWidget(const SizedBox.shrink());
        await tester.pump();
        verifyNever(sdk.runIdleMaintenance);
      },
    );

    test('persists >= 6h cooldown timestamp across ProviderContainer restarts', () async {
      final tempDir = Directory.systemTemp.createTempSync('auto_idle_persist_');
      addTearDown(() {
        if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
      });
      final sdk = _MockChatCoreSdk();
      var now = DateTime.utc(2026, 11, 27, 8);
      when(sdk.runIdleMaintenance).thenAnswer(
        (_) async => const MaintenanceReportDto(reclaimedBytes: 4096, walCheckpointed: true),
      );

      // Process 1 runs idle maintenance and writes .chat_sqlite_auto_idle_ms
      final c1 = ProviderContainer(
        overrides: <Override>[
          chatCoreSdkProvider.overrideWithValue(sdk),
          sqliteAutoIdleClockProvider.overrideWithValue(() => now),
          sqliteAutoIdleDelayProvider.overrideWithValue(const Duration(milliseconds: 15)),
          sqliteAutoIdleStorageDirProvider.overrideWithValue(tempDir.path),
        ],
      );
      final sub1 = c1.listen(sqliteAutoIdleSchedulerProvider, (_, __) {});
      c1.read(sqliteAutoIdleSchedulerProvider.notifier).onLifecycleChanged(
            AppLifecyclePhase.background,
          );
      await Future<void>.delayed(const Duration(milliseconds: 40));
      verify(sdk.runIdleMaintenance).called(1);
      sub1.close();
      c1.dispose();

      // Process 2 (3h later, < 6h) must honor persisted timestamp and NOT schedule/run
      now = now.add(const Duration(hours: 3));
      final c2 = ProviderContainer(
        overrides: <Override>[
          chatCoreSdkProvider.overrideWithValue(sdk),
          sqliteAutoIdleClockProvider.overrideWithValue(() => now),
          sqliteAutoIdleDelayProvider.overrideWithValue(const Duration(milliseconds: 15)),
          sqliteAutoIdleStorageDirProvider.overrideWithValue(tempDir.path),
        ],
      );
      addTearDown(c2.dispose);
      final sub2 = c2.listen(sqliteAutoIdleSchedulerProvider, (_, __) {});
      addTearDown(sub2.close);
      final scheduler2 = c2.read(sqliteAutoIdleSchedulerProvider.notifier);
      scheduler2.onLifecycleChanged(AppLifecyclePhase.background);
      expect(c2.read(sqliteAutoIdleSchedulerProvider).hasPendingTimer, isFalse);
      await Future<void>.delayed(const Duration(milliseconds: 40));
      verifyNoMoreInteractions(sdk);

      // Advance past >= 6h total -> schedules and runs again
      now = now.add(const Duration(hours: 3, minutes: 1));
      scheduler2.onLifecycleChanged(AppLifecyclePhase.foreground);
      scheduler2.onLifecycleChanged(AppLifecyclePhase.background);
      expect(c2.read(sqliteAutoIdleSchedulerProvider).hasPendingTimer, isTrue);
      await Future<void>.delayed(const Duration(milliseconds: 40));
      verify(sdk.runIdleMaintenance).called(1);
    });
  });
}
