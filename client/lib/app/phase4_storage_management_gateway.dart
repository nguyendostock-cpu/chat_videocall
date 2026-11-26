import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/entities/storage/storage_management_gateway.dart';
import 'package:chat_client/shared/sdk/sdk_storage_management_interface.dart';

/// FSD Layer 6 (`app`) adapter wiring [StorageManagementGateway] to `core-sdk` FRB v2
/// (`S-Phase 1`).
class FrbStorageManagementGateway implements StorageManagementGateway {
  const FrbStorageManagementGateway(this._sdk);

  final ChatStorageManagementSdk _sdk;

  @override
  Future<StorageBreakdown> inspectStorageBreakdown({
    int? hostAvailableBytes,
    String? stagingDirPath,
  }) async {
    final dto = await _sdk.inspectStorageBreakdown(
      hostAvailableBytes: hostAvailableBytes,
      stagingDirPath: stagingDirPath,
    );
    return StorageBreakdown(
      availableBytes: dto.availableBytes,
      probeSource: dto.probeSource,
      alertLevel: _mapAlertLevel(dto.alertLevel),
      sqliteDbBytes: dto.sqliteDbBytes,
      sqliteWalBytes: dto.sqliteWalBytes,
      sqliteShmBytes: dto.sqliteShmBytes,
      sqliteKeymetaBytes: dto.sqliteKeymetaBytes,
      sqliteReclaimableBytes: dto.sqliteReclaimableBytes,
      imagesBytes: dto.imagesBytes,
      videosBytes: dto.videosBytes,
      audioBytes: dto.audioBytes,
      documentsBytes: dto.documentsBytes,
      thumbnailsBytes: dto.thumbnailsBytes,
      orphansAndTempBytes: dto.orphansAndTempBytes,
      recoverableUnder14dBytes: dto.recoverableUnder14dBytes,
      localOnlyOver14dBytes: dto.localOnlyOver14dBytes,
      totalAppBytes: dto.totalAppBytes,
      mediaCacheQuotaBytes: dto.mediaCacheQuotaBytes,
      cleanupMode: StorageCleanupMode.fromWire(dto.cleanupMode),
      perConversation: dto.perConversation
          .map(
            (item) => ConversationStorageUsage(
              conversationId: item.conversationId,
              title: item.title,
              totalBytes: item.totalBytes,
              recoverableUnder14dBytes: item.recoverableUnder14dBytes,
              localOnlyOver14dBytes: item.localOnlyOver14dBytes,
              itemCount: item.itemCount,
            ),
          )
          .toList(growable: false),
    );
  }

  @override
  Future<StorageCleanupResult> executeStorageCleanup(StorageCleanupPlan plan) async {
    final dto = await _sdk.executeStorageCleanup(
      StorageCleanupPlanDto(
        cleanOrphansAndTemp: plan.cleanOrphansAndTemp,
        cleanRecoverableMediaUnder14d: plan.cleanRecoverableMediaUnder14d,
        cleanLocalOnlyMediaOver14d: plan.cleanLocalOnlyMediaOver14d,
        explicitPermanentLossAck: plan.explicitPermanentLossAck,
        optimizeSqliteInPlace: plan.optimizeSqliteInPlace,
        conversationIdFilter: plan.conversationIdFilter,
        stagingDirPath: plan.stagingDirPath,
      ),
    );
    return StorageCleanupResult(
      freedOrphansBytes: dto.freedOrphansBytes,
      freedRecoverableMediaBytes: dto.freedRecoverableMediaBytes,
      freedLocalOnlyMediaBytes: dto.freedLocalOnlyMediaBytes,
      sqliteReclaimedBytes: dto.sqliteReclaimedBytes,
      totalFreedBytes: dto.totalFreedBytes,
      evictedEntries: dto.evictedEntries,
      textMessagesPreserved: dto.textMessagesPreserved,
    );
  }

  @override
  Future<StoragePolicy> getStoragePolicy() async {
    final dto = await _sdk.getStoragePolicy();
    return StoragePolicy(
      cleanupMode: StorageCleanupMode.fromWire(dto.cleanupMode),
      mediaCacheQuotaBytes: dto.mediaCacheQuotaBytes,
    );
  }

  @override
  Future<StoragePolicy> setStoragePolicy(StoragePolicy policy) async {
    final dto = await _sdk.setStoragePolicy(
      StoragePolicyDto(
        cleanupMode: policy.cleanupMode.wireValue,
        mediaCacheQuotaBytes: policy.mediaCacheQuotaBytes,
      ),
    );
    return StoragePolicy(
      cleanupMode: StorageCleanupMode.fromWire(dto.cleanupMode),
      mediaCacheQuotaBytes: dto.mediaCacheQuotaBytes,
    );
  }

  @override
  Future<StorageHealthState> reportHostAvailableDiskBytes(int availableBytes) async {
    final dto = await _sdk.reportHostAvailableDiskBytes(availableBytes);
    return StorageHealthState(
      freeBytes: dto.availableBytes,
      thresholdBytes: dto.thresholdBytes,
      reclaimableMediaBytes: dto.remainingCacheBytes,
      autoEvictedBytes: dto.freedBytes,
      lastFreedBytes: dto.freedBytes,
      textMessagesPreserved: dto.textMessagesPreserved,
      probeSource: 'HOST_NATIVE',
    );
  }

  StorageAlertLevel _mapAlertLevel(StorageAlertLevelDto dto) {
    return switch (dto) {
      StorageAlertLevelDto.none => StorageAlertLevel.none,
      StorageAlertLevelDto.info => StorageAlertLevel.info,
      StorageAlertLevelDto.warning => StorageAlertLevel.warning,
      StorageAlertLevelDto.critical => StorageAlertLevel.critical,
    };
  }
}
