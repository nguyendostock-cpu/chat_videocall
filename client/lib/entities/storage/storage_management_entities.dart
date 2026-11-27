/// Tier-2 warning threshold (`200 MiB`, `ADR-S2`).
const int kStorageWarningThresholdBytes = 200 * 1024 * 1024;

/// Tier-1 info threshold (`500 MiB`, `ADR-S2`).
const int kStorageInfoThresholdBytes = 500 * 1024 * 1024;

/// Default media cache soft quota (`500 MiB`, `ADR-S2`).
const int kDefaultMediaCacheQuotaBytes = 500 * 1024 * 1024;

/// Preset soft media cache quota options (`250 MB`, `500 MB`, `1 GB`, `2 GB`).
const int kMediaQuota250Mb = 250 * 1024 * 1024;
const int kMediaQuota500Mb = 500 * 1024 * 1024;
const int kMediaQuota1Gb = 1024 * 1024 * 1024;
const int kMediaQuota2Gb = 2 * 1024 * 1024 * 1024;
const List<int> kMediaCacheQuotaOptionsBytes = <int>[
  kMediaQuota250Mb,
  kMediaQuota500Mb,
  kMediaQuota1Gb,
  kMediaQuota2Gb,
];

/// Snooze window (`24h`) for Tier-1 info alerts.
const int kStorageInfoDismissDurationMs = 24 * 60 * 60 * 1000;

/// 3-tier storage warning level (`500 MB / 200 MB / 50 MB`).
enum StorageAlertLevel {
  none,
  info,
  warning,
  critical,
}

/// Persisted storage cleanup policy mode (`ADR-S2`).
enum StorageCleanupMode {
  askBeforeFree,
  autoCleanRecoverableUnder14d;

  String get wireValue => switch (this) {
        StorageCleanupMode.askBeforeFree => 'ASK_BEFORE_FREE',
        StorageCleanupMode.autoCleanRecoverableUnder14d => 'AUTO_CLEAN_RECOVERABLE_UNDER_14D',
      };

  static StorageCleanupMode fromWire(String raw) {
    return raw.trim().toUpperCase() == 'AUTO_CLEAN_RECOVERABLE_UNDER_14D'
        ? StorageCleanupMode.autoCleanRecoverableUnder14d
        : StorageCleanupMode.askBeforeFree;
  }
}

/// Per-conversation media cache storage footprint.
class ConversationStorageUsage {
  const ConversationStorageUsage({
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

/// Complete read-only client storage breakdown snapshot (`ADR-S2`, `STO-05`).
class StorageBreakdown {
  const StorageBreakdown({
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
  final StorageAlertLevel alertLevel;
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
  final StorageCleanupMode cleanupMode;
  final List<ConversationStorageUsage> perConversation;

  int get sqliteTotalBytes => sqliteDbBytes + sqliteWalBytes + sqliteShmBytes + sqliteKeymetaBytes;

  int get tempAndThumbnailsBytes => orphansAndTempBytes + thumbnailsBytes;

  int get mediaTotalBytes =>
      imagesBytes + videosBytes + audioBytes + documentsBytes + thumbnailsBytes;

  int get safeReclaimableBytes =>
      tempAndThumbnailsBytes + recoverableUnder14dBytes + sqliteReclaimableBytes;

  bool get isFallbackProbe => probeSource.trim().toUpperCase() == 'FALLBACK';

  StorageBreakdown copyWith({
    int? mediaCacheQuotaBytes,
    StorageCleanupMode? cleanupMode,
  }) {
    return StorageBreakdown(
      availableBytes: availableBytes,
      probeSource: probeSource,
      alertLevel: alertLevel,
      sqliteDbBytes: sqliteDbBytes,
      sqliteWalBytes: sqliteWalBytes,
      sqliteShmBytes: sqliteShmBytes,
      sqliteKeymetaBytes: sqliteKeymetaBytes,
      sqliteReclaimableBytes: sqliteReclaimableBytes,
      imagesBytes: imagesBytes,
      videosBytes: videosBytes,
      audioBytes: audioBytes,
      documentsBytes: documentsBytes,
      thumbnailsBytes: thumbnailsBytes,
      orphansAndTempBytes: orphansAndTempBytes,
      recoverableUnder14dBytes: recoverableUnder14dBytes,
      localOnlyOver14dBytes: localOnlyOver14dBytes,
      totalAppBytes: totalAppBytes,
      mediaCacheQuotaBytes: mediaCacheQuotaBytes ?? this.mediaCacheQuotaBytes,
      cleanupMode: cleanupMode ?? this.cleanupMode,
      perConversation: perConversation,
    );
  }
}

/// Consent-gated cleanup plan submitted by the user (`S-Phase 1`).
class StorageCleanupPlan {
  const StorageCleanupPlan({
    this.cleanOrphansAndTemp = true,
    this.cleanRecoverableMediaUnder14d = true,
    this.cleanLocalOnlyMediaOver14d = false,
    this.explicitPermanentLossAck = false,
    this.optimizeSqliteInPlace = true,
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

  bool get hasAnySelection =>
      cleanOrphansAndTemp ||
      cleanRecoverableMediaUnder14d ||
      cleanLocalOnlyMediaOver14d ||
      optimizeSqliteInPlace;

  /// Estimates total reclaimable bytes for live UI preview before execution.
  int estimatedReclaimBytes({
    StorageBreakdown? breakdown,
    int fallbackRecoverableBytes = 0,
  }) {
    if (breakdown == null) {
      return cleanRecoverableMediaUnder14d ? fallbackRecoverableBytes : 0;
    }
    final room = conversationIdFilter == null
        ? null
        : breakdown.perConversation
            .where((c) => c.conversationId == conversationIdFilter)
            .firstOrNull;
    var total = 0;
    if (cleanOrphansAndTemp && room == null) total += breakdown.tempAndThumbnailsBytes;
    if (cleanRecoverableMediaUnder14d) {
      total += room?.recoverableUnder14dBytes ?? breakdown.recoverableUnder14dBytes;
    }
    if (cleanLocalOnlyMediaOver14d) {
      total += room?.localOnlyOver14dBytes ?? breakdown.localOnlyOver14dBytes;
    }
    if (optimizeSqliteInPlace) total += breakdown.sqliteReclaimableBytes;
    return total;
  }

  StorageCleanupPlan copyWith({
    bool? cleanOrphansAndTemp,
    bool? cleanRecoverableMediaUnder14d,
    bool? cleanLocalOnlyMediaOver14d,
    bool? explicitPermanentLossAck,
    bool? optimizeSqliteInPlace,
    String? conversationIdFilter,
    String? stagingDirPath,
  }) {
    return StorageCleanupPlan(
      cleanOrphansAndTemp: cleanOrphansAndTemp ?? this.cleanOrphansAndTemp,
      cleanRecoverableMediaUnder14d:
          cleanRecoverableMediaUnder14d ?? this.cleanRecoverableMediaUnder14d,
      cleanLocalOnlyMediaOver14d: cleanLocalOnlyMediaOver14d ?? this.cleanLocalOnlyMediaOver14d,
      explicitPermanentLossAck: explicitPermanentLossAck ?? this.explicitPermanentLossAck,
      optimizeSqliteInPlace: optimizeSqliteInPlace ?? this.optimizeSqliteInPlace,
      conversationIdFilter: conversationIdFilter ?? this.conversationIdFilter,
      stagingDirPath: stagingDirPath ?? this.stagingDirPath,
    );
  }
}

/// Detailed byte-reclamation report returned after executing [StorageCleanupPlan].
class StorageCleanupResult {
  const StorageCleanupResult({
    required this.freedOrphansBytes,
    required this.freedRecoverableMediaBytes,
    required this.freedLocalOnlyMediaBytes,
    required this.sqliteReclaimedBytes,
    required this.totalFreedBytes,
    required this.evictedEntries,
    this.textMessagesPreserved = true,
  });

  final int freedOrphansBytes;
  final int freedRecoverableMediaBytes;
  final int freedLocalOnlyMediaBytes;
  final int sqliteReclaimedBytes;
  final int totalFreedBytes;
  final int evictedEntries;
  final bool textMessagesPreserved;
}

/// Persisted user storage policy (`local_meta`).
class StoragePolicy {
  const StoragePolicy({
    this.cleanupMode = StorageCleanupMode.askBeforeFree,
    this.mediaCacheQuotaBytes = kDefaultMediaCacheQuotaBytes,
  });

  final StorageCleanupMode cleanupMode;
  final int mediaCacheQuotaBytes;
}
