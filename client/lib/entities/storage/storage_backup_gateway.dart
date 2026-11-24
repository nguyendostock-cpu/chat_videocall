import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Abstract storage, encrypted backup, LAN QR transfer, and low-disk LRU gateway (`WP-39`/`WP-40`).
abstract interface class StorageBackupGateway {
  Future<EncryptedDbState> getEncryptedDbStatus();

  Stream<EncryptedDbState> migrateDbEncryptInPlace();

  Future<EncryptedDbState> unlockEncryptedDb({String? recoveryPassphrase});

  Stream<BackupProgressState> exportEncryptedBackup({
    required String outputPath,
    required String passphrase,
  });

  Stream<BackupProgressState> importEncryptedBackup({
    required String inputPath,
    required String passphrase,
  });

  Future<LanTransferSessionState> startLanTransferSender();

  Future<LanTransferSessionState> getLanTransferSenderStatus();

  Future<LanTransferSessionState> connectLanTransferReceiver({required String pairingUri});

  Stream<LanTransferSessionState> confirmLanSasAndTransfer({required bool accepted});

  Stream<LanTransferSessionState> resumeLanTransfer({required int fromChunk});

  Future<LanTransferSessionState> cancelAndRollbackLanTransfer();

  Future<StorageHealthState> getStorageHealth();

  Future<StorageHealthState> evictMediaCacheLru();
}

/// Default Wave 2 fallback until Wave 3 (`WP-40`) wires FRB v2 `core-sdk` storage/backup APIs.
class FallbackStorageBackupGateway implements StorageBackupGateway {
  const FallbackStorageBackupGateway();

  @override
  Future<EncryptedDbState> getEncryptedDbStatus() async => const EncryptedDbState();

  @override
  Stream<EncryptedDbState> migrateDbEncryptInPlace() {
    return Stream<EncryptedDbState>.error(
      UnimplementedError('migrateDbEncryptInPlace requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<EncryptedDbState> unlockEncryptedDb({String? recoveryPassphrase}) {
    return Future<EncryptedDbState>.error(
      UnimplementedError('unlockEncryptedDb requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Stream<BackupProgressState> exportEncryptedBackup({
    required String outputPath,
    required String passphrase,
  }) {
    return Stream<BackupProgressState>.error(
      UnimplementedError('exportEncryptedBackup requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Stream<BackupProgressState> importEncryptedBackup({
    required String inputPath,
    required String passphrase,
  }) {
    return Stream<BackupProgressState>.error(
      UnimplementedError('importEncryptedBackup requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<LanTransferSessionState> startLanTransferSender() {
    return Future<LanTransferSessionState>.error(
      UnimplementedError('startLanTransferSender requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<LanTransferSessionState> getLanTransferSenderStatus() {
    return Future<LanTransferSessionState>.error(
      UnimplementedError('getLanTransferSenderStatus requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<LanTransferSessionState> connectLanTransferReceiver({required String pairingUri}) {
    return Future<LanTransferSessionState>.error(
      UnimplementedError('connectLanTransferReceiver requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Stream<LanTransferSessionState> confirmLanSasAndTransfer({required bool accepted}) {
    return Stream<LanTransferSessionState>.error(
      UnimplementedError('confirmLanSasAndTransfer requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Stream<LanTransferSessionState> resumeLanTransfer({required int fromChunk}) {
    return Stream<LanTransferSessionState>.error(
      UnimplementedError('resumeLanTransfer requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<LanTransferSessionState> cancelAndRollbackLanTransfer() {
    return Future<LanTransferSessionState>.error(
      UnimplementedError('cancelAndRollbackLanTransfer requires Wave 3 WP-40 FRB wiring.'),
    );
  }

  @override
  Future<StorageHealthState> getStorageHealth() async => const StorageHealthState();

  @override
  Future<StorageHealthState> evictMediaCacheLru() {
    return Future<StorageHealthState>.error(
      UnimplementedError('evictMediaCacheLru requires Wave 3 WP-40 FRB wiring.'),
    );
  }
}

/// Riverpod provider exposing [StorageBackupGateway]; overridden by `WP-40` and unit/widget tests.
final storageBackupGatewayProvider = Provider<StorageBackupGateway>(
  (ref) => const FallbackStorageBackupGateway(),
);
