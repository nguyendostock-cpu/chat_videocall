import 'package:chat_client/app/phase4_storage_management_gateway.dart';
import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/entities/storage/storage_management_gateway.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/src/rust/api/dto_phase4.dart' as frb_p4;
import 'package:chat_client/src/rust/api/dto_storage.dart' as frb_sto;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockStorageBackupGateway extends Mock implements StorageBackupGateway {}

class _MockStorageManagementGateway extends Mock implements StorageManagementGateway {}

class _FakeLegacyRustLibApi extends Fake implements frb_gen.RustLibApi {}

class _FakeStorageRustLibApi extends Fake implements frb_gen.RustLibApi {
  BigInt? lastHostBytes;
  String? lastStagingDir;
  frb_sto.StorageCleanupPlanDto? lastPlan;
  frb_sto.StoragePolicyDto? lastPolicy;

  @override
  Future<frb_sto.StorageBreakdownDto> crateApiStorageManagementInspectStorageBreakdown({
    BigInt? hostAvailableBytes,
    String? stagingDirPath,
  }) async {
    lastHostBytes = hostAvailableBytes;
    lastStagingDir = stagingDirPath;
    return frb_sto.StorageBreakdownDto(
      availableBytes: hostAvailableBytes ?? BigInt.from(120 * 1024 * 1024),
      probeSource: 'HOST_NATIVE',
      alertLevel: frb_sto.StorageAlertLevelDto.warning,
      sqliteDbBytes: BigInt.from(12 * 1024 * 1024),
      sqliteWalBytes: BigInt.from(2 * 1024 * 1024),
      sqliteShmBytes: BigInt.from(32 * 1024),
      sqliteKeymetaBytes: BigInt.from(128),
      sqliteReclaimableBytes: BigInt.from(4 * 1024 * 1024),
      imagesBytes: BigInt.from(20 * 1024 * 1024),
      videosBytes: BigInt.from(30 * 1024 * 1024),
      audioBytes: BigInt.from(2 * 1024 * 1024),
      documentsBytes: BigInt.from(5 * 1024 * 1024),
      thumbnailsBytes: BigInt.from(3 * 1024 * 1024),
      orphansAndTempBytes: BigInt.from(6 * 1024 * 1024),
      recoverableUnder14DBytes: BigInt.from(40 * 1024 * 1024),
      localOnlyOver14DBytes: BigInt.from(17 * 1024 * 1024),
      totalAppBytes: BigInt.from(80 * 1024 * 1024),
      mediaCacheQuotaBytes: BigInt.from(500 * 1024 * 1024),
      cleanupMode: 'ASK_BEFORE_FREE',
      perConversation: <frb_sto.ConversationStorageUsageDto>[
        frb_sto.ConversationStorageUsageDto(
          conversationId: 'c-1',
          title: 'Design Team',
          totalBytes: BigInt.from(57 * 1024 * 1024),
          recoverableUnder14DBytes: BigInt.from(40 * 1024 * 1024),
          localOnlyOver14DBytes: BigInt.from(17 * 1024 * 1024),
          itemCount: BigInt.from(18),
        ),
      ],
    );
  }

  @override
  Future<frb_sto.StorageCleanupResultDto> crateApiStorageManagementExecuteStorageCleanup({
    required frb_sto.StorageCleanupPlanDto plan,
  }) async {
    lastPlan = plan;
    return frb_sto.StorageCleanupResultDto(
      freedOrphansBytes: BigInt.from(9 * 1024 * 1024),
      freedRecoverableMediaBytes: BigInt.from(40 * 1024 * 1024),
      freedLocalOnlyMediaBytes: BigInt.zero,
      sqliteReclaimedBytes: BigInt.from(4 * 1024 * 1024),
      totalFreedBytes: BigInt.from(53 * 1024 * 1024),
      evictedEntries: BigInt.from(14),
      textMessagesPreserved: true,
    );
  }

  @override
  Future<frb_sto.StoragePolicyDto> crateApiStorageManagementGetStoragePolicy() async {
    return lastPolicy ??
        frb_sto.StoragePolicyDto(
          cleanupMode: 'ASK_BEFORE_FREE',
          mediaCacheQuotaBytes: BigInt.from(500 * 1024 * 1024),
        );
  }

  @override
  Future<frb_sto.StoragePolicyDto> crateApiStorageManagementSetStoragePolicy({
    required frb_sto.StoragePolicyDto policy,
  }) async {
    lastPolicy = policy;
    return policy;
  }

  @override
  Future<frb_p4.StoragePressureReportDto> crateApiStorageManagementReportHostAvailableDiskBytes({
    required BigInt availableBytes,
  }) async {
    lastHostBytes = availableBytes;
    return frb_p4.StoragePressureReportDto(
      availableBytes: availableBytes,
      thresholdBytes: BigInt.from(50 * 1024 * 1024),
      lowStorageActive: availableBytes < BigInt.from(50 * 1024 * 1024),
      freedBytes: BigInt.zero,
      remainingCacheBytes: BigInt.from(40 * 1024 * 1024),
      textMessagesPreserved: true,
    );
  }
}

StorageBreakdown _sampleBreakdown({
  int availableBytes = 140 * 1024 * 1024,
  String probeSource = 'HOST_NATIVE',
  StorageAlertLevel alertLevel = StorageAlertLevel.warning,
}) {
  return StorageBreakdown(
    availableBytes: availableBytes,
    probeSource: probeSource,
    alertLevel: alertLevel,
    sqliteDbBytes: 10 * 1024 * 1024,
    sqliteWalBytes: 2 * 1024 * 1024,
    sqliteShmBytes: 32 * 1024,
    sqliteKeymetaBytes: 128,
    sqliteReclaimableBytes: 4 * 1024 * 1024,
    imagesBytes: 18 * 1024 * 1024,
    videosBytes: 22 * 1024 * 1024,
    audioBytes: 2 * 1024 * 1024,
    documentsBytes: 3 * 1024 * 1024,
    thumbnailsBytes: 2 * 1024 * 1024,
    orphansAndTempBytes: 5 * 1024 * 1024,
    recoverableUnder14dBytes: 35 * 1024 * 1024,
    localOnlyOver14dBytes: 10 * 1024 * 1024,
    totalAppBytes: 64 * 1024 * 1024,
    mediaCacheQuotaBytes: 500 * 1024 * 1024,
    cleanupMode: StorageCleanupMode.askBeforeFree,
    perConversation: const <ConversationStorageUsage>[],
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  setUpAll(() {
    registerFallbackValue(const StorageCleanupPlan());
  });

  group('Platform storage MethodChannel wire helpers (ADR-S3 & STO-07)', () {
    const channel = MethodChannel('chat.videocall/platform_storage');

    tearDown(() {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, null);
    });

    test('invokes wire methods cleanly and degrades safely on plugin errors', () async {
      final calls = <MethodCall>[];
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(
        channel,
        (call) async {
          calls.add(call);
          return switch (call.method) {
            'getAvailableDiskBytes' => 180 * 1024 * 1024,
            'getMediaStagingDir' => '  /tmp/chat_videocall/media_staging  ',
            'excludeFromBackup' => true,
            _ => null,
          };
        },
      );

      final bytes = await queryNativeAvailableDiskBytes(path: '/data/app');
      final staging = await resolveMediaStagingDirPath();
      final excluded = await excludeFromBackupBestEffort(<String>[' /app/media_cache ', '']);

      expect(bytes, 180 * 1024 * 1024);
      expect(staging, '/tmp/chat_videocall/media_staging');
      expect(excluded, isTrue);
      expect(calls[0].arguments, <String, Object?>{'path': '/data/app'});
      expect(calls[2].arguments, <String, Object?>{
        'paths': <String>['/app/media_cache'],
      });

      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(
        channel,
        (_) async => throw PlatformException(code: 'UNAVAILABLE'),
      );
      expect(await queryNativeAvailableDiskBytes(), isNull);
      expect(await resolveMediaStagingDirPath(), isNull);
      expect(await excludeFromBackupBestEffort(<String>['/app/media_cache']), isFalse);
      expect(await excludeFromBackupBestEffort(const <String>[]), isFalse);
    });
  });

  group('FrbStorageManagementMixin, Gateway & L10n headroom mapping', () {
    test(
      'maps breakdown, cleanup plan/result, policy and preserves UnimplementedError on legacy fakes',
      () async {
        final api = _FakeStorageRustLibApi();
        final sdk = FrbChatCoreSdk(api: api);
        final gateway = FrbStorageManagementGateway(sdk);

        final reported = await gateway.reportHostAvailableDiskBytes(150 * 1024 * 1024);
        expect(reported.freeBytes, 150 * 1024 * 1024);
        expect(reported.probeSource, 'HOST_NATIVE');

        final breakdown = await gateway.inspectStorageBreakdown(
          hostAvailableBytes: 150 * 1024 * 1024,
          stagingDirPath: '/cache/media_staging',
        );
        expect(breakdown.alertLevel, StorageAlertLevel.warning);
        expect(breakdown.recoverableUnder14dBytes, 40 * 1024 * 1024);
        expect(breakdown.localOnlyOver14dBytes, 17 * 1024 * 1024);
        expect(breakdown.perConversation.single.conversationId, 'c-1');
        expect(api.lastStagingDir, '/cache/media_staging');

        const plan = StorageCleanupPlan(stagingDirPath: '/cache/media_staging');
        final res = await gateway.executeStorageCleanup(plan);
        expect(res.totalFreedBytes, 53 * 1024 * 1024);
        expect(res.textMessagesPreserved, isTrue);
        expect(api.lastPlan?.cleanRecoverableMediaUnder14D, isTrue);
        expect(api.lastPlan?.cleanLocalOnlyMediaOver14D, isFalse);

        final updatedPolicy = await gateway.setStoragePolicy(
          const StoragePolicy(
            cleanupMode: StorageCleanupMode.autoCleanRecoverableUnder14d,
            mediaCacheQuotaBytes: 1024 * 1024 * 1024,
          ),
        );
        expect(updatedPolicy.cleanupMode, StorageCleanupMode.autoCleanRecoverableUnder14d);
        expect((await gateway.getStoragePolicy()).mediaCacheQuotaBytes, 1024 * 1024 * 1024);

        final legacySdk = FrbChatCoreSdk(api: _FakeLegacyRustLibApi());
        await expectLater(legacySdk.inspectStorageBreakdown(), throwsA(isA<UnimplementedError>()));
      },
    );

    test('resolves error.storage.insufficient_headroom in VI and EN', () {
      const err = CoreError(
        code: CoreErrorCode.quotaExceeded,
        isRetryable: false,
        userHintKey: L10nKeys.errorStorageInsufficientHeadroom,
      );
      expect(
        resolveCoreErrorMessage(err),
        L10nStorageMessages.vi[L10nStorageMessages.errorInsufficientHeadroom],
      );
      expect(
        L10nKeys.resolve(L10nKeys.errorStorageInsufficientHeadroom, locale: L10nKeys.localeEn),
        L10nStorageMessages.en[L10nStorageMessages.errorInsufficientHeadroom],
      );
    });
  });

  group('StoragePressureController (3-tier probe, consent-gated cleanup & 24h dismiss)', () {
    late _MockStorageBackupGateway backupGateway;
    late _MockStorageManagementGateway managementGateway;

    setUp(() {
      backupGateway = _MockStorageBackupGateway();
      managementGateway = _MockStorageManagementGateway();
    });

    test(
      'refresh probes native bytes, reports host bytes, merges breakdown & keeps fallback honest',
      () async {
        when(backupGateway.getStorageHealth).thenAnswer(
          (_) async => const StorageHealthState(
            freeBytes: 140 * 1024 * 1024,
            reclaimableMediaBytes: 20 * 1024 * 1024,
          ),
        );
        when(() => managementGateway.reportHostAvailableDiskBytes(140 * 1024 * 1024)).thenAnswer(
          (_) async => const StorageHealthState(
            freeBytes: 140 * 1024 * 1024,
            probeSource: 'HOST_NATIVE',
          ),
        );
        when(
          () => managementGateway.inspectStorageBreakdown(
            hostAvailableBytes: 140 * 1024 * 1024,
            stagingDirPath: '/tmp/media_staging',
          ),
        ).thenAnswer(
          (_) async => _sampleBreakdown(
            probeSource: 'FALLBACK',
          ),
        );

        final container = ProviderContainer(
          overrides: <Override>[
            storageBackupGatewayProvider.overrideWithValue(backupGateway),
            storageManagementGatewayProvider.overrideWithValue(managementGateway),
            nativeAvailableDiskBytesProbeProvider.overrideWithValue(
              ({String? path}) async => 140 * 1024 * 1024,
            ),
            mediaStagingDirPathResolverProvider.overrideWithValue(() async => '/tmp/media_staging'),
          ],
        );
        addTearDown(container.dispose);

        final ctrl = container.read(storagePressureControllerProvider.notifier);
        await Future<void>.delayed(Duration.zero);
        clearInteractions(managementGateway);

        await ctrl.refresh();
        final state = container.read(storagePressureControllerProvider);

        expect(state.effectiveAlertLevel, StorageAlertLevel.warning);
        expect(state.isLowStorage, isFalse);
        expect(state.isFallbackProbe, isTrue);
        expect(state.breakdown, isNotNull);
        expect(state.reclaimableMediaBytes, 46 * 1024 * 1024);
        verify(() => managementGateway.reportHostAvailableDiskBytes(140 * 1024 * 1024)).called(1);
      },
    );

    test('blocks unacknowledged >=14d cleanup, runs valid plan, and snoozes info alert for 24h',
        () async {
      var nowMs = 1760000000000;
      when(backupGateway.getStorageHealth).thenAnswer(
        (_) async => const StorageHealthState(freeBytes: 320 * 1024 * 1024),
      );
      when(
        () => managementGateway.inspectStorageBreakdown(
          hostAvailableBytes: any(named: 'hostAvailableBytes'),
          stagingDirPath: any(named: 'stagingDirPath'),
        ),
      ).thenAnswer(
        (_) async => _sampleBreakdown(
          availableBytes: 320 * 1024 * 1024,
          alertLevel: StorageAlertLevel.info,
        ),
      );
      when(() => managementGateway.executeStorageCleanup(any())).thenAnswer(
        (_) async => const StorageCleanupResult(
          freedOrphansBytes: 7 * 1024 * 1024,
          freedRecoverableMediaBytes: 35 * 1024 * 1024,
          freedLocalOnlyMediaBytes: 0,
          sqliteReclaimedBytes: 4 * 1024 * 1024,
          totalFreedBytes: 46 * 1024 * 1024,
          evictedEntries: 9,
        ),
      );

      final container = ProviderContainer(
        overrides: <Override>[
          storageBackupGatewayProvider.overrideWithValue(backupGateway),
          storageManagementGatewayProvider.overrideWithValue(managementGateway),
          nativeAvailableDiskBytesProbeProvider.overrideWithValue(({String? path}) async => null),
          mediaStagingDirPathResolverProvider.overrideWithValue(() async => '/cache/staging'),
          storageClockMsProvider.overrideWithValue(() => nowMs),
        ],
      );
      addTearDown(container.dispose);

      final ctrl = container.read(storagePressureControllerProvider.notifier);
      await ctrl.refresh();

      // Negative space: empty selection or missing permanent-loss ack is rejected before gateway.
      final emptyResult = await ctrl.executeCleanup(
        const StorageCleanupPlan(
          cleanOrphansAndTemp: false,
          cleanRecoverableMediaUnder14d: false,
          optimizeSqliteInPlace: false,
        ),
      );
      final unackedDestructive = await ctrl.executeCleanup(
        const StorageCleanupPlan(cleanLocalOnlyMediaOver14d: true),
      );
      expect(emptyResult, isNull);
      expect(unackedDestructive, isNull);
      verifyNever(() => managementGateway.executeStorageCleanup(any()));

      // Happy path: confirmed plan executes and preserves 100% text messages.
      final result = await ctrl.executeCleanup(const StorageCleanupPlan());
      expect(result?.totalFreedBytes, 46 * 1024 * 1024);
      expect(container.read(storagePressureControllerProvider).lastFreedBytes, 46 * 1024 * 1024);
      expect(container.read(storagePressureControllerProvider).textMessagesPreserved, isTrue);

      // Tier-1 24h dismiss window
      ctrl.dismissInfoAlertFor24Hours();
      final snoozed = container.read(storagePressureControllerProvider);
      expect(snoozed.isInfoAlertDismissed(nowMs + 1000), isTrue);
      nowMs += kStorageInfoDismissDurationMs;
      expect(snoozed.isInfoAlertDismissed(nowMs), isFalse);
    });
  });
}
