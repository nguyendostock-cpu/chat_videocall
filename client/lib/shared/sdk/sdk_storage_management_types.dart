/// Pure-Dart storage management DTOs mirrored from `core-sdk/src/api/dto_storage.rs`.
///
/// Kept in `shared/sdk/` with zero `entities/` or `src/rust/` imports to satisfy FSD layering.
enum StorageAlertLevelDto {
  none,
  info,
  warning,
  critical,
}

class ConversationStorageUsageDto {
  const ConversationStorageUsageDto({
    required this.conversationId,
    required this.title,
    required this.totalBytes,
    required this.recoverableUnder14dBytes,
    required this.localOnlyOver14dBytes,
    required this.itemCount,
  });

  final String conversationId;
  final String title;
  final int totalBytes;
  final int recoverableUnder14dBytes;
  final int localOnlyOver14dBytes;
  final int itemCount;
}

class StorageBreakdownDto {
  const StorageBreakdownDto({
    required this.availableBytes,
    required this.probeSource,
    required this.alertLevel,
    required this.sqliteDbBytes,
    required this.sqliteWalBytes,
    required this.sqliteShmBytes,
    required this.sqliteKeymetaBytes,
    required this.sqliteReclaimableBytes,
    required this.imagesBytes,
    required this.videosBytes,
    required this.audioBytes,
    required this.documentsBytes,
    required this.thumbnailsBytes,
    required this.orphansAndTempBytes,
    required this.recoverableUnder14dBytes,
    required this.localOnlyOver14dBytes,
    required this.totalAppBytes,
    required this.mediaCacheQuotaBytes,
    required this.cleanupMode,
    required this.perConversation,
  });

  final int availableBytes;
  final String probeSource;
  final StorageAlertLevelDto alertLevel;
  final int sqliteDbBytes;
  final int sqliteWalBytes;
  final int sqliteShmBytes;
  final int sqliteKeymetaBytes;
  final int sqliteReclaimableBytes;
  final int imagesBytes;
  final int videosBytes;
  final int audioBytes;
  final int documentsBytes;
  final int thumbnailsBytes;
  final int orphansAndTempBytes;
  final int recoverableUnder14dBytes;
  final int localOnlyOver14dBytes;
  final int totalAppBytes;
  final int mediaCacheQuotaBytes;
  final String cleanupMode;
  final List<ConversationStorageUsageDto> perConversation;
}

class StorageCleanupPlanDto {
  const StorageCleanupPlanDto({
    required this.cleanOrphansAndTemp,
    required this.cleanRecoverableMediaUnder14d,
    required this.cleanLocalOnlyMediaOver14d,
    required this.explicitPermanentLossAck,
    required this.optimizeSqliteInPlace,
    this.conversationIdFilter,
    this.stagingDirPath,
  });

  final bool cleanOrphansAndTemp;
  final bool cleanRecoverableMediaUnder14d;
  final bool cleanLocalOnlyMediaOver14d;
  final bool explicitPermanentLossAck;
  final bool optimizeSqliteInPlace;
  final String? conversationIdFilter;
  final String? stagingDirPath;
}

class StorageCleanupResultDto {
  const StorageCleanupResultDto({
    required this.freedOrphansBytes,
    required this.freedRecoverableMediaBytes,
    required this.freedLocalOnlyMediaBytes,
    required this.sqliteReclaimedBytes,
    required this.totalFreedBytes,
    required this.evictedEntries,
    required this.textMessagesPreserved,
  });

  final int freedOrphansBytes;
  final int freedRecoverableMediaBytes;
  final int freedLocalOnlyMediaBytes;
  final int sqliteReclaimedBytes;
  final int totalFreedBytes;
  final int evictedEntries;
  final bool textMessagesPreserved;
}

class StoragePolicyDto {
  const StoragePolicyDto({
    required this.cleanupMode,
    required this.mediaCacheQuotaBytes,
  });

  final String cleanupMode;
  final int mediaCacheQuotaBytes;
}
