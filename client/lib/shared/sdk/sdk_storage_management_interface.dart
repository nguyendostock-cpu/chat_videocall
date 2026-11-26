import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_phase4_types.dart';
import 'package:chat_client/shared/sdk/sdk_storage_management_types.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

export 'package:chat_client/shared/sdk/sdk_storage_management_types.dart';

/// Storage management SDK interface (`S-Phase 1`, `ADR-S2/S3/S4`) implemented by
/// [FrbChatCoreSdk] without breaking legacy [ChatCoreSdk] or [ChatPhase4Sdk] test mocks.
abstract interface class ChatStorageManagementSdk {
  Future<StorageBreakdownDto> inspectStorageBreakdown({
    int? hostAvailableBytes,
    String? stagingDirPath,
  });

  Future<StorageCleanupResultDto> executeStorageCleanup(StorageCleanupPlanDto plan);

  Future<StoragePolicyDto> getStoragePolicy();

  Future<StoragePolicyDto> setStoragePolicy(StoragePolicyDto policy);

  Future<StoragePressureReportDto> reportHostAvailableDiskBytes(int availableBytes);
}

/// Default fallback when [chatCoreSdkProvider] is overridden by a legacy mock.
class UnimplementedChatStorageManagementSdk implements ChatStorageManagementSdk {
  const UnimplementedChatStorageManagementSdk();

  Never _unsupported(String method) {
    throw UnimplementedError('$method requires a ChatStorageManagementSdk implementation.');
  }

  @override
  Future<StorageBreakdownDto> inspectStorageBreakdown({
    int? hostAvailableBytes,
    String? stagingDirPath,
  }) async =>
      _unsupported('inspectStorageBreakdown');

  @override
  Future<StorageCleanupResultDto> executeStorageCleanup(StorageCleanupPlanDto plan) async =>
      _unsupported('executeStorageCleanup');

  @override
  Future<StoragePolicyDto> getStoragePolicy() async => _unsupported('getStoragePolicy');

  @override
  Future<StoragePolicyDto> setStoragePolicy(StoragePolicyDto policy) async =>
      _unsupported('setStoragePolicy');

  @override
  Future<StoragePressureReportDto> reportHostAvailableDiskBytes(int availableBytes) async =>
      _unsupported('reportHostAvailableDiskBytes');
}

/// Riverpod provider resolving [ChatStorageManagementSdk] from [chatCoreSdkProvider].
final chatStorageManagementSdkProvider = Provider<ChatStorageManagementSdk>((ref) {
  try {
    final coreSdk = ref.watch(chatCoreSdkProvider);
    if (coreSdk case final ChatStorageManagementSdk storageSdk) {
      return storageSdk;
    }
  } on Object {
    // Fallback when chatCoreSdkProvider is not overridden in isolated widget tests.
  }
  return const UnimplementedChatStorageManagementSdk();
});
