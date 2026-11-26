import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Abstract gateway for read-only storage breakdown, consent-gated cleanup, policy,
/// and host-native disk free reporting (`S-Phase 1`, `ADR-S2/S3/S4`).
abstract interface class StorageManagementGateway {
  Future<StorageBreakdown> inspectStorageBreakdown({
    int? hostAvailableBytes,
    String? stagingDirPath,
  });

  Future<StorageCleanupResult> executeStorageCleanup(StorageCleanupPlan plan);

  Future<StoragePolicy> getStoragePolicy();

  Future<StoragePolicy> setStoragePolicy(StoragePolicy policy);

  Future<StorageHealthState> reportHostAvailableDiskBytes(int availableBytes);
}

/// Default fallback throwing [UnimplementedError] so legacy tests without storage management
/// overrides degrade safely without breaking existing [StorageBackupGateway] mocks.
class FallbackStorageManagementGateway implements StorageManagementGateway {
  const FallbackStorageManagementGateway();

  Never _unsupported(String method) {
    throw UnimplementedError('$method requires FrbStorageManagementGateway wiring.');
  }

  @override
  Future<StorageBreakdown> inspectStorageBreakdown({
    int? hostAvailableBytes,
    String? stagingDirPath,
  }) async =>
      _unsupported('inspectStorageBreakdown');

  @override
  Future<StorageCleanupResult> executeStorageCleanup(StorageCleanupPlan plan) async =>
      _unsupported('executeStorageCleanup');

  @override
  Future<StoragePolicy> getStoragePolicy() async => _unsupported('getStoragePolicy');

  @override
  Future<StoragePolicy> setStoragePolicy(StoragePolicy policy) async =>
      _unsupported('setStoragePolicy');

  @override
  Future<StorageHealthState> reportHostAvailableDiskBytes(int availableBytes) async =>
      _unsupported('reportHostAvailableDiskBytes');
}

/// Riverpod provider exposing [StorageManagementGateway]; wired in `app/bootstrap.dart`.
final storageManagementGatewayProvider = Provider<StorageManagementGateway>(
  (ref) => const FallbackStorageManagementGateway(),
);
