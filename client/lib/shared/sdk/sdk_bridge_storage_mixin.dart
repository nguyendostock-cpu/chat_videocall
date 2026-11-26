import 'package:chat_client/shared/sdk/sdk_bridge_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_phase4_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_storage_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_phase4_types.dart';
import 'package:chat_client/shared/sdk/sdk_storage_management_types.dart';
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;

/// Storage management FRB v2 operations mixin for [FrbChatCoreSdk] (`S-Phase 1`).
///
/// Only files inside `client/lib/shared/sdk/**` may import `src/rust/**`.
mixin FrbStorageManagementMixin {
  frb_gen.RustLibApi get frbApi;

  Future<T> _guardStorageFrbCall<T>(Future<T> Function() action) async {
    try {
      return await action();
    } on UnimplementedError {
      rethrow;
    } catch (error, stackTrace) {
      Error.throwWithStackTrace(mapFrbError(error), stackTrace);
    }
  }

  Future<StorageBreakdownDto> inspectStorageBreakdown({
    int? hostAvailableBytes,
    String? stagingDirPath,
  }) {
    return _guardStorageFrbCall(() async {
      final raw = await frbApi.crateApiStorageManagementInspectStorageBreakdown(
        hostAvailableBytes: hostAvailableBytes != null ? BigInt.from(hostAvailableBytes) : null,
        stagingDirPath: stagingDirPath,
      );
      return fromFrbStorageBreakdown(raw);
    });
  }

  Future<StorageCleanupResultDto> executeStorageCleanup(StorageCleanupPlanDto plan) {
    return _guardStorageFrbCall(() async {
      final raw = await frbApi.crateApiStorageManagementExecuteStorageCleanup(
        plan: toFrbStorageCleanupPlan(plan),
      );
      return fromFrbStorageCleanupResult(raw);
    });
  }

  Future<StoragePolicyDto> getStoragePolicy() {
    return _guardStorageFrbCall(() async {
      final raw = await frbApi.crateApiStorageManagementGetStoragePolicy();
      return fromFrbStoragePolicy(raw);
    });
  }

  Future<StoragePolicyDto> setStoragePolicy(StoragePolicyDto policy) {
    return _guardStorageFrbCall(() async {
      final raw = await frbApi.crateApiStorageManagementSetStoragePolicy(
        policy: toFrbStoragePolicy(policy),
      );
      return fromFrbStoragePolicy(raw);
    });
  }

  Future<StoragePressureReportDto> reportHostAvailableDiskBytes(int availableBytes) {
    return _guardStorageFrbCall(() async {
      final raw = await frbApi.crateApiStorageManagementReportHostAvailableDiskBytes(
        availableBytes: BigInt.from(availableBytes),
      );
      return fromFrbStoragePressureReport(raw);
    });
  }
}
