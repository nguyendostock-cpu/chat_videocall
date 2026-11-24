/// Phase 4 pure-Dart DTOs mirrored from `core-sdk/src/api/dto_phase4.rs` (`api-design.md` §4.2).
///
/// Kept in `shared/sdk/` with zero `entities/` imports to satisfy FSD unidirectional layering.
class DbEncryptionStatusDto {
  const DbEncryptionStatusDto({
    required this.isEncrypted,
    required this.vfsScheme,
    required this.schemaVersion,
    required this.keymetaVerified,
    required this.isLocked,
    required this.messageCount,
  });

  final bool isEncrypted;
  final String vfsScheme;
  final int schemaVersion;
  final bool keymetaVerified;
  final bool isLocked;
  final int messageCount;
}

class DbEncryptionMigrationReportDto {
  const DbEncryptionMigrationReportDto({
    required this.migratedFromPlaintext,
    required this.pagesEncrypted,
    required this.totalPages,
    required this.integrityOk,
    required this.durationMs,
  });

  final bool migratedFromPlaintext;
  final int pagesEncrypted;
  final int totalPages;
  final bool integrityOk;
  final int durationMs;
}

class BackupExportReportDto {
  const BackupExportReportDto({
    required this.archivePath,
    required this.archiveSizeBytes,
    required this.messageCount,
    required this.sha256Hex,
  });

  final String archivePath;
  final int archiveSizeBytes;
  final int messageCount;
  final String sha256Hex;
}

class BackupImportReportDto {
  const BackupImportReportDto({
    required this.importedMessages,
    required this.deduplicatedMessages,
    required this.tombstonesApplied,
    required this.ftsReindexed,
  });

  final int importedMessages;
  final int deduplicatedMessages;
  final int tombstonesApplied;
  final bool ftsReindexed;
}

class LanTransferSessionDto {
  const LanTransferSessionDto({
    required this.sessionId,
    required this.qrPayload,
    required this.sasCode,
    required this.listenAddr,
    required this.totalChunks,
    required this.totalBytes,
  });

  final String sessionId;
  final String qrPayload;
  final String sasCode;
  final String listenAddr;
  final int totalChunks;
  final int totalBytes;
}

class LanTransferProgressDto {
  const LanTransferProgressDto({
    required this.sessionId,
    required this.direction,
    required this.sasCode,
    required this.completedChunks,
    required this.totalChunks,
    required this.bytesTransferred,
    required this.totalBytes,
    required this.state,
    required this.mergedMessages,
    required this.deduplicatedMessages,
    required this.tombstonesApplied,
  });

  final String sessionId;
  final String direction;
  final String sasCode;
  final int completedChunks;
  final int totalChunks;
  final int bytesTransferred;
  final int totalBytes;
  final String state;
  final int mergedMessages;
  final int deduplicatedMessages;
  final int tombstonesApplied;
}

class StoragePressureReportDto {
  const StoragePressureReportDto({
    required this.availableBytes,
    required this.thresholdBytes,
    required this.lowStorageActive,
    required this.freedBytes,
    required this.remainingCacheBytes,
    required this.textMessagesPreserved,
  });

  final int availableBytes;
  final int thresholdBytes;
  final bool lowStorageActive;
  final int freedBytes;
  final int remainingCacheBytes;
  final bool textMessagesPreserved;
}

class E2eeDeviceKeysStatusDto {
  const E2eeDeviceKeysStatusDto({
    required this.deviceId,
    required this.identityKeyVersion,
    required this.signedPrekeyId,
    required this.availableOneTimePrekeys,
  });

  final String deviceId;
  final int identityKeyVersion;
  final int signedPrekeyId;
  final int availableOneTimePrekeys;
}

class SafetyNumberDto {
  const SafetyNumberDto({
    required this.peerUserId,
    required this.peerDisplayName,
    required this.peerUsername,
    required this.numeric60Digits,
    required this.fingerprintHex,
    required this.trustStatus,
    required this.isVerified,
    this.verifiedAtMs,
  });

  final String peerUserId;
  final String peerDisplayName;
  final String peerUsername;
  final String numeric60Digits;
  final String fingerprintHex;
  final String trustStatus;
  final bool isVerified;
  final int? verifiedAtMs;
}

class E2eeKeyChangeNoticeDto {
  const E2eeKeyChangeNoticeDto({
    required this.conversationId,
    required this.peerUserId,
    required this.peerDisplayName,
    required this.peerUsername,
    required this.detectedAtMs,
    required this.newFingerprintHex,
  });

  final String conversationId;
  final String peerUserId;
  final String peerDisplayName;
  final String peerUsername;
  final int detectedAtMs;
  final String newFingerprintHex;
}

class ConversationE2eeStatusDto {
  const ConversationE2eeStatusDto({
    required this.conversationId,
    required this.e2eeEnabled,
    required this.sframeEnabled,
    required this.currentSframeEpoch,
    required this.hasUnackedKeyChange,
    required this.hasDesyncedSessions,
    required this.safetyNumbers,
    required this.activeKeyChanges,
    required this.desyncMessageIds,
  });

  final String conversationId;
  final bool e2eeEnabled;
  final bool sframeEnabled;
  final int currentSframeEpoch;
  final bool hasUnackedKeyChange;
  final bool hasDesyncedSessions;
  final List<SafetyNumberDto> safetyNumbers;
  final List<E2eeKeyChangeNoticeDto> activeKeyChanges;
  final List<String> desyncMessageIds;
}

class SframeKeyMaterialDto {
  const SframeKeyMaterialDto({
    required this.roomId,
    required this.epoch,
    required this.keyId,
    required this.keyB64,
  });

  final String roomId;
  final int epoch;
  final int keyId;
  final String keyB64;
}

class NseSpoolIngestReportDto {
  const NseSpoolIngestReportDto({
    required this.filesScanned,
    required this.messagesIngested,
    required this.duplicatesSkipped,
    required this.filesDeleted,
  });

  final int filesScanned;
  final int messagesIngested;
  final int duplicatesSkipped;
  final int filesDeleted;
}

class TelemetryStatusDto {
  const TelemetryStatusDto({
    required this.optInEnabled,
    required this.sampleRateBps,
    required this.queuedEvents,
    this.lastFlushedAtMs,
  });

  final bool optInEnabled;
  final int sampleRateBps;
  final int queuedEvents;
  final int? lastFlushedAtMs;
}

class MediaRegionOptionDto {
  const MediaRegionOptionDto({
    required this.regionId,
    required this.displayName,
    required this.latencyMs,
    required this.isHealthy,
  });

  final String regionId;
  final String displayName;
  final int latencyMs;
  final bool isHealthy;
}

class MediaRegionStatusDto {
  const MediaRegionStatusDto({
    required this.activeRegion,
    required this.failoverApplied,
    required this.fallbackRegions,
    required this.availableRegions,
    this.preferredRegion,
  });

  final String? preferredRegion;
  final String activeRegion;
  final bool failoverApplied;
  final List<String> fallbackRegions;
  final List<MediaRegionOptionDto> availableRegions;
}

class TransportDiagnosticsDto {
  const TransportDiagnosticsDto({
    required this.activeTransport,
    required this.isUdpBlocked,
    required this.smartHeartbeatSecs,
    required this.isRelearningHeartbeat,
    required this.activeMediaRegion,
    required this.preferredMediaRegion,
    required this.availableRegions,
    this.quicFallbackMs,
  });

  final String activeTransport;
  final bool isUdpBlocked;
  final int? quicFallbackMs;
  final int smartHeartbeatSecs;
  final bool isRelearningHeartbeat;
  final String activeMediaRegion;
  final String preferredMediaRegion;
  final List<MediaRegionOptionDto> availableRegions;
}
