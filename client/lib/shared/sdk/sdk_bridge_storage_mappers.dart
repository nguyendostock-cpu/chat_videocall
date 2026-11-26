import 'package:chat_client/shared/sdk/sdk_storage_management_types.dart';
import 'package:chat_client/src/rust/api/dto_storage.dart' as frb_sto;

/// Maps generated FRB v2 storage management DTOs into pure-Dart `shared/sdk` DTOs (`S-Phase 1`).
///
/// Only files inside `client/lib/shared/sdk/**` may import `src/rust/**`.
StorageAlertLevelDto fromFrbStorageAlertLevel(frb_sto.StorageAlertLevelDto raw) {
  return switch (raw) {
    frb_sto.StorageAlertLevelDto.none => StorageAlertLevelDto.none,
    frb_sto.StorageAlertLevelDto.info => StorageAlertLevelDto.info,
    frb_sto.StorageAlertLevelDto.warning => StorageAlertLevelDto.warning,
    frb_sto.StorageAlertLevelDto.critical => StorageAlertLevelDto.critical,
  };
}

ConversationStorageUsageDto fromFrbConversationStorageUsage(
  frb_sto.ConversationStorageUsageDto raw,
) {
  return ConversationStorageUsageDto(
    conversationId: raw.conversationId,
    title: raw.title,
    totalBytes: raw.totalBytes.toInt(),
    recoverableUnder14dBytes: raw.recoverableUnder14DBytes.toInt(),
    localOnlyOver14dBytes: raw.localOnlyOver14DBytes.toInt(),
    itemCount: raw.itemCount.toInt(),
  );
}

StorageBreakdownDto fromFrbStorageBreakdown(frb_sto.StorageBreakdownDto raw) {
  return StorageBreakdownDto(
    availableBytes: raw.availableBytes.toInt(),
    probeSource: raw.probeSource,
    alertLevel: fromFrbStorageAlertLevel(raw.alertLevel),
    sqliteDbBytes: raw.sqliteDbBytes.toInt(),
    sqliteWalBytes: raw.sqliteWalBytes.toInt(),
    sqliteShmBytes: raw.sqliteShmBytes.toInt(),
    sqliteKeymetaBytes: raw.sqliteKeymetaBytes.toInt(),
    sqliteReclaimableBytes: raw.sqliteReclaimableBytes.toInt(),
    imagesBytes: raw.imagesBytes.toInt(),
    videosBytes: raw.videosBytes.toInt(),
    audioBytes: raw.audioBytes.toInt(),
    documentsBytes: raw.documentsBytes.toInt(),
    thumbnailsBytes: raw.thumbnailsBytes.toInt(),
    orphansAndTempBytes: raw.orphansAndTempBytes.toInt(),
    recoverableUnder14dBytes: raw.recoverableUnder14DBytes.toInt(),
    localOnlyOver14dBytes: raw.localOnlyOver14DBytes.toInt(),
    totalAppBytes: raw.totalAppBytes.toInt(),
    mediaCacheQuotaBytes: raw.mediaCacheQuotaBytes.toInt(),
    cleanupMode: raw.cleanupMode,
    perConversation: List<ConversationStorageUsageDto>.unmodifiable(
      raw.perConversation.map(fromFrbConversationStorageUsage),
    ),
  );
}

frb_sto.StorageCleanupPlanDto toFrbStorageCleanupPlan(StorageCleanupPlanDto plan) {
  return frb_sto.StorageCleanupPlanDto(
    cleanOrphansAndTemp: plan.cleanOrphansAndTemp,
    cleanRecoverableMediaUnder14D: plan.cleanRecoverableMediaUnder14d,
    cleanLocalOnlyMediaOver14D: plan.cleanLocalOnlyMediaOver14d,
    explicitPermanentLossAck: plan.explicitPermanentLossAck,
    optimizeSqliteInPlace: plan.optimizeSqliteInPlace,
    conversationIdFilter: plan.conversationIdFilter,
    stagingDirPath: plan.stagingDirPath,
  );
}

StorageCleanupResultDto fromFrbStorageCleanupResult(frb_sto.StorageCleanupResultDto raw) {
  return StorageCleanupResultDto(
    freedOrphansBytes: raw.freedOrphansBytes.toInt(),
    freedRecoverableMediaBytes: raw.freedRecoverableMediaBytes.toInt(),
    freedLocalOnlyMediaBytes: raw.freedLocalOnlyMediaBytes.toInt(),
    sqliteReclaimedBytes: raw.sqliteReclaimedBytes.toInt(),
    totalFreedBytes: raw.totalFreedBytes.toInt(),
    evictedEntries: raw.evictedEntries.toInt(),
    textMessagesPreserved: raw.textMessagesPreserved,
  );
}

StoragePolicyDto fromFrbStoragePolicy(frb_sto.StoragePolicyDto raw) {
  return StoragePolicyDto(
    cleanupMode: raw.cleanupMode,
    mediaCacheQuotaBytes: raw.mediaCacheQuotaBytes.toInt(),
  );
}

frb_sto.StoragePolicyDto toFrbStoragePolicy(StoragePolicyDto policy) {
  return frb_sto.StoragePolicyDto(
    cleanupMode: policy.cleanupMode,
    mediaCacheQuotaBytes: BigInt.from(policy.mediaCacheQuotaBytes),
  );
}
