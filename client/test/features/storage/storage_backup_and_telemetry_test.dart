import 'dart:convert';

import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/entities/transport/telemetry_transport_gateway.dart';
import 'package:chat_client/entities/transport/transport_telemetry_entities.dart';
import 'package:chat_client/features/settings/telemetry_transport_controller.dart';
import 'package:chat_client/features/storage/backup_transfer_controller.dart';
import 'package:chat_client/features/storage/encrypted_db_controller.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockStorageBackupGateway extends Mock implements StorageBackupGateway {}

class _MockTelemetryTransportGateway extends Mock implements TelemetryTransportGateway {}

void main() {
  group('EncryptedDbController, BackupTransferController & LanTransferController (`US-032`)', () {
    late _MockStorageBackupGateway gateway;

    setUp(() {
      gateway = _MockStorageBackupGateway();
      when(() => gateway.getEncryptedDbStatus()).thenAnswer((_) async => const EncryptedDbState());
      when(() => gateway.getStorageHealth()).thenAnswer((_) async => const StorageHealthState());
    });

    test('should encrypt SQLite in-place and unlock when keychain is locked', () async {
      // Arrange
      when(() => gateway.migrateDbEncryptInPlace()).thenAnswer(
        (_) => Stream<EncryptedDbState>.fromIterable(const <EncryptedDbState>[
          EncryptedDbState(
            status: EncryptedDbStatus.migrating,
            migrationPercent: 50,
            encryptedPages: 120,
            totalPages: 240,
          ),
          EncryptedDbState(
            status: EncryptedDbStatus.encrypted,
            migrationPercent: 100,
            encryptedPages: 240,
            totalPages: 240,
            messageCount: 12450,
          ),
        ]),
      );
      when(() => gateway.unlockEncryptedDb(recoveryPassphrase: 'my-strong-password'))
          .thenAnswer((_) async => const EncryptedDbState(status: EncryptedDbStatus.encrypted));

      final container = ProviderContainer(
        overrides: [storageBackupGatewayProvider.overrideWithValue(gateway)],
      );
      addTearDown(container.dispose);
      final sub = container.listen(encryptedDbControllerProvider, (_, __) {});
      addTearDown(sub.close);
      await Future<void>.delayed(Duration.zero);

      // Act & Assert
      await container.read(encryptedDbControllerProvider.notifier).startEncryptInPlace();
      expect(container.read(encryptedDbControllerProvider).status, EncryptedDbStatus.encrypted);
      expect(container.read(encryptedDbControllerProvider).messageCount, 12450);

      final unlocked = await container
          .read(encryptedDbControllerProvider.notifier)
          .unlockDatabase(recoveryPassphrase: 'my-strong-password');
      expect(unlocked, isTrue);
    });

    test('should handle Backup export/import and invalid passphrase error', () async {
      // Arrange
      when(
        () => gateway.exportEncryptedBackup(
          outputPath: 'out.cchatbak',
          passphrase: 'pass-12345678',
        ),
      ).thenAnswer(
        (_) => Stream<BackupProgressState>.value(
          const BackupProgressState(
            phase: BackupTransferPhase.completed,
            percent: 100,
            mergedCount: 500,
          ),
        ),
      );
      when(
        () => gateway.importEncryptedBackup(inputPath: 'bad.cchatbak', passphrase: 'wrong-pass123'),
      ).thenAnswer(
        (_) => Stream<BackupProgressState>.error(
          const CoreError(
            code: CoreErrorCode.unauthenticated,
            isRetryable: false,
            userHintKey: L10nKeys.backupInvalidPassphrase,
          ),
        ),
      );

      final container = ProviderContainer(
        overrides: [storageBackupGatewayProvider.overrideWithValue(gateway)],
      );
      addTearDown(container.dispose);

      // Act 1: Export succeeds
      await container
          .read(backupTransferControllerProvider.notifier)
          .startExport(outputPath: 'out.cchatbak', passphrase: 'pass-12345678');
      expect(
        container.read(backupTransferControllerProvider).phase,
        BackupTransferPhase.completed,
      );

      // Act 2: Import with wrong passphrase maps to localized error
      await container
          .read(backupTransferControllerProvider.notifier)
          .startImport(inputPath: 'bad.cchatbak', passphrase: 'wrong-pass123');
      final bad = container.read(backupTransferControllerProvider);
      expect(bad.phase, BackupTransferPhase.error);
      expect(bad.errorMessage, L10nKeys.resolve(L10nKeys.backupInvalidPassphrase));
    });

    test('should handle LAN QR transfer interruption at 60% with both Resume and Rollback',
        () async {
      // Arrange
      when(() => gateway.connectLanTransferReceiver(pairingUri: 'lan://192.168.1.5:9444?k=abc'))
          .thenAnswer(
        (_) async => const LanTransferSessionState(
          role: LanTransferRole.receiver,
          phase: LanTransferPhase.awaitingSasConfirm,
          sasCode: '482-917',
        ),
      );
      when(() => gateway.confirmLanSasAndTransfer(accepted: true)).thenAnswer(
        (_) => Stream<LanTransferSessionState>.value(
          const LanTransferSessionState(
            role: LanTransferRole.receiver,
            phase: LanTransferPhase.interrupted,
            sasCode: '482-917',
            percent: 60,
            doneChunks: 600,
            totalChunks: 1000,
          ),
        ),
      );
      when(() => gateway.resumeLanTransfer(fromChunk: 600)).thenAnswer(
        (_) => Stream<LanTransferSessionState>.value(
          const LanTransferSessionState(
            role: LanTransferRole.receiver,
            phase: LanTransferPhase.completed,
            percent: 100,
            doneChunks: 1000,
            totalChunks: 1000,
            mergedMessages: 12450,
            deduplicatedMessages: 320,
            tombstonesApplied: 14,
          ),
        ),
      );
      when(() => gateway.cancelAndRollbackLanTransfer()).thenAnswer(
        (_) async => const LanTransferSessionState(
          role: LanTransferRole.receiver,
          phase: LanTransferPhase.completed,
        ),
      );

      final container = ProviderContainer(
        overrides: [storageBackupGatewayProvider.overrideWithValue(gateway)],
      );
      addTearDown(container.dispose);
      final notifier = container.read(lanTransferControllerProvider.notifier);

      // Act 1: Connect & hit 60% interruption
      await notifier.connectReceiver('lan://192.168.1.5:9444?k=abc');
      await notifier.confirmSas(accepted: true);
      final at60 = container.read(lanTransferControllerProvider);
      expect(at60.phase, LanTransferPhase.interrupted);
      expect(at60.percent, 60);
      expect(at60.doneChunks, 600);
      expect(at60.existingDbIntact, isTrue);

      // Act 2: Resume from 60% -> completes 100%
      await notifier.resumeFromCheckpoint();
      final done = container.read(lanTransferControllerProvider);
      expect(done.phase, LanTransferPhase.completed);
      expect(done.mergedMessages, 12450);

      // Act 3: Interrupt again & Rollback cleanly
      await notifier.confirmSas(accepted: true);
      await notifier.cancelAndRollback();
      final rolledBack = container.read(lanTransferControllerProvider);
      expect(rolledBack.existingDbIntact, isTrue);
      expect(rolledBack.percent, 0);
    });
  });

  group('StoragePressureController (`< 50 MB`) & TelemetryTransportController (`false` default)',
      () {
    late _MockStorageBackupGateway storageGateway;
    late _MockTelemetryTransportGateway telemetryGateway;

    setUp(() {
      storageGateway = _MockStorageBackupGateway();
      telemetryGateway = _MockTelemetryTransportGateway();
      when(() => storageGateway.getEncryptedDbStatus())
          .thenAnswer((_) async => const EncryptedDbState());
    });

    test('should detect < 50 MB low storage and clear media cache preserving text messages',
        () async {
      // Arrange
      when(() => storageGateway.getStorageHealth()).thenAnswer(
        (_) async => const StorageHealthState(
          freeBytes: 34 * 1024 * 1024,
          reclaimableMediaBytes: 46 * 1024 * 1024,
        ),
      );
      when(() => storageGateway.evictMediaCacheLru()).thenAnswer(
        (_) async => const StorageHealthState(
          freeBytes: 80 * 1024 * 1024,
          lastFreedBytes: 46 * 1024 * 1024,
        ),
      );

      final container = ProviderContainer(
        overrides: [storageBackupGatewayProvider.overrideWithValue(storageGateway)],
      );
      addTearDown(container.dispose);
      final sub = container.listen(storagePressureControllerProvider, (_, __) {});
      addTearDown(sub.close);
      await Future<void>.delayed(Duration.zero);

      expect(container.read(storagePressureControllerProvider).isLowStorage, isTrue);
      expect(container.read(storagePressureControllerProvider).textMessagesPreserved, isTrue);

      // Act
      final ok =
          await container.read(storagePressureControllerProvider.notifier).quickClearMediaCache();

      // Assert
      expect(ok, isTrue);
      final after = container.read(storagePressureControllerProvider);
      expect(after.isLowStorage, isFalse);
      expect(after.textMessagesPreserved, isTrue);
      expect(after.lastFreedBytes, 46 * 1024 * 1024);
    });

    test('Telemetry defaults strictly to false and sample JSON contains zero PII keys', () async {
      // Arrange
      when(() => telemetryGateway.getTelemetryOptIn()).thenAnswer((_) async => false);
      when(() => telemetryGateway.getTransportStatus()).thenAnswer(
        (_) async => const TransportRegionStatus(
          smartHeartbeatSecs: 180,
        ),
      );
      when(() => telemetryGateway.setTelemetryOptIn(true)).thenAnswer((_) async {});
      when(() => telemetryGateway.getTelemetrySamplePreview())
          .thenAnswer((_) async => kDefaultZeroPiiTelemetrySampleJson);

      final container = ProviderContainer(
        overrides: [telemetryTransportGatewayProvider.overrideWithValue(telemetryGateway)],
      );
      addTearDown(container.dispose);

      // Assert initial default is strictly false
      expect(
        container.read(telemetryTransportControllerProvider).telemetry.telemetryEnabled,
        isFalse,
      );

      await Future<void>.delayed(Duration.zero);
      final notifier = container.read(telemetryTransportControllerProvider.notifier);

      // Act: Load sample JSON and toggle opt-in
      final sample = await notifier.loadSamplePreview();
      expect(sample, isNotNull);
      final decoded = jsonDecode(sample!) as Map<String, Object?>;
      expect(decoded.containsKey('user_id'), isFalse);
      expect(decoded.containsKey('username'), isFalse);
      expect(decoded.containsKey('ip'), isFalse);

      await notifier.setTelemetryOptIn(true);
      expect(
        container.read(telemetryTransportControllerProvider).telemetry.telemetryEnabled,
        isTrue,
      );

      notifier.applyTransportChanged(
        mode: TransportModeKind.wss,
        isUdpBlocked: true,
        smartHeartbeatSecs: 30,
        isRelearningHeartbeat: true,
      );
      final transport = container.read(telemetryTransportControllerProvider).transport;
      expect(transport.transportMode, TransportModeKind.wss);
      expect(transport.smartHeartbeatSecs, 30);
    });
  });
}
