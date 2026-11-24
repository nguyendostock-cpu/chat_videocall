import 'package:chat_client/shared/sdk/sdk_phase4_types.dart';
import 'package:chat_client/src/rust/api/dto_phase4.dart' as frb_p4;

/// Maps generated FRB v2 Phase 4 DTOs into pure-Dart `shared/sdk` DTOs (`WP-40`).
DbEncryptionStatusDto fromFrbDbEncryptionStatus(frb_p4.DbEncryptionStatusDto raw) {
  return DbEncryptionStatusDto(
    isEncrypted: raw.isEncrypted,
    vfsScheme: raw.vfsScheme,
    schemaVersion: raw.schemaVersion,
    keymetaVerified: raw.keymetaVerified,
    isLocked: raw.isLocked,
    messageCount: raw.messageCount.toInt(),
  );
}

DbEncryptionMigrationReportDto fromFrbDbMigrationReport(frb_p4.DbEncryptionMigrationReportDto raw) {
  return DbEncryptionMigrationReportDto(
    migratedFromPlaintext: raw.migratedFromPlaintext,
    pagesEncrypted: raw.pagesEncrypted.toInt(),
    totalPages: raw.totalPages.toInt(),
    integrityOk: raw.integrityOk,
    durationMs: raw.durationMs.toInt(),
  );
}

BackupExportReportDto fromFrbBackupExportReport(frb_p4.BackupExportReportDto raw) {
  return BackupExportReportDto(
    archivePath: raw.archivePath,
    archiveSizeBytes: raw.archiveSizeBytes.toInt(),
    messageCount: raw.messageCount.toInt(),
    sha256Hex: raw.sha256Hex,
  );
}

BackupImportReportDto fromFrbBackupImportReport(frb_p4.BackupImportReportDto raw) {
  return BackupImportReportDto(
    importedMessages: raw.importedMessages.toInt(),
    deduplicatedMessages: raw.deduplicatedMessages.toInt(),
    tombstonesApplied: raw.tombstonesApplied.toInt(),
    ftsReindexed: raw.ftsReindexed,
  );
}

LanTransferSessionDto fromFrbLanTransferSession(frb_p4.LanTransferSessionDto raw) {
  return LanTransferSessionDto(
    sessionId: raw.sessionId,
    qrPayload: raw.qrPayload,
    sasCode: raw.sasCode,
    listenAddr: raw.listenAddr,
    totalChunks: raw.totalChunks,
    totalBytes: raw.totalBytes.toInt(),
  );
}

LanTransferProgressDto fromFrbLanTransferProgress(frb_p4.LanTransferProgressDto raw) {
  return LanTransferProgressDto(
    sessionId: raw.sessionId,
    direction: raw.direction,
    sasCode: raw.sasCode,
    completedChunks: raw.completedChunks,
    totalChunks: raw.totalChunks,
    bytesTransferred: raw.bytesTransferred.toInt(),
    totalBytes: raw.totalBytes.toInt(),
    state: raw.state,
    mergedMessages: raw.mergedMessages.toInt(),
    deduplicatedMessages: raw.deduplicatedMessages.toInt(),
    tombstonesApplied: raw.tombstonesApplied.toInt(),
  );
}

StoragePressureReportDto fromFrbStoragePressureReport(frb_p4.StoragePressureReportDto raw) {
  return StoragePressureReportDto(
    availableBytes: raw.availableBytes.toInt(),
    thresholdBytes: raw.thresholdBytes.toInt(),
    lowStorageActive: raw.lowStorageActive,
    freedBytes: raw.freedBytes.toInt(),
    remainingCacheBytes: raw.remainingCacheBytes.toInt(),
    textMessagesPreserved: raw.textMessagesPreserved,
  );
}

E2eeDeviceKeysStatusDto fromFrbE2eeDeviceKeysStatus(frb_p4.E2eeDeviceKeysStatusDto raw) {
  return E2eeDeviceKeysStatusDto(
    deviceId: raw.deviceId,
    identityKeyVersion: raw.identityKeyVersion,
    signedPrekeyId: raw.signedPrekeyId,
    availableOneTimePrekeys: raw.availableOneTimePrekeys,
  );
}

SafetyNumberDto fromFrbSafetyNumber(frb_p4.SafetyNumberDto raw) {
  return SafetyNumberDto(
    peerUserId: raw.peerUserId,
    peerDisplayName: raw.peerDisplayName,
    peerUsername: raw.peerUsername,
    numeric60Digits: raw.numeric60Digits,
    fingerprintHex: raw.fingerprintHex,
    trustStatus: raw.trustStatus,
    isVerified: raw.isVerified,
    verifiedAtMs: raw.verifiedAtMs?.toInt(),
  );
}

E2eeKeyChangeNoticeDto fromFrbE2eeKeyChangeNotice(frb_p4.E2eeKeyChangeNoticeDto raw) {
  return E2eeKeyChangeNoticeDto(
    conversationId: raw.conversationId,
    peerUserId: raw.peerUserId,
    peerDisplayName: raw.peerDisplayName,
    peerUsername: raw.peerUsername,
    detectedAtMs: raw.detectedAtMs.toInt(),
    newFingerprintHex: raw.newFingerprintHex,
  );
}

ConversationE2eeStatusDto fromFrbConversationE2eeStatus(frb_p4.ConversationE2eeStatusDto raw) {
  return ConversationE2eeStatusDto(
    conversationId: raw.conversationId,
    e2eeEnabled: raw.e2EeEnabled,
    sframeEnabled: raw.sframeEnabled,
    currentSframeEpoch: raw.currentSframeEpoch,
    hasUnackedKeyChange: raw.hasUnackedKeyChange,
    hasDesyncedSessions: raw.hasDesyncedSessions,
    safetyNumbers: raw.safetyNumbers.map(fromFrbSafetyNumber).toList(),
    activeKeyChanges: raw.activeKeyChanges.map(fromFrbE2eeKeyChangeNotice).toList(),
    desyncMessageIds: List<String>.unmodifiable(raw.desyncMessageIds),
  );
}

SframeKeyMaterialDto fromFrbSframeKeyMaterial(frb_p4.SframeKeyMaterialDto raw) {
  return SframeKeyMaterialDto(
    roomId: raw.roomId,
    epoch: raw.epoch,
    keyId: raw.keyId,
    keyB64: raw.keyB64,
  );
}

NseSpoolIngestReportDto fromFrbNseSpoolIngestReport(frb_p4.NseSpoolIngestReportDto raw) {
  return NseSpoolIngestReportDto(
    filesScanned: raw.filesScanned,
    messagesIngested: raw.messagesIngested,
    duplicatesSkipped: raw.duplicatesSkipped,
    filesDeleted: raw.filesDeleted,
  );
}

TelemetryStatusDto fromFrbTelemetryStatus(frb_p4.TelemetryStatusDto raw) {
  return TelemetryStatusDto(
    optInEnabled: raw.optInEnabled,
    sampleRateBps: raw.sampleRateBps,
    queuedEvents: raw.queuedEvents,
    lastFlushedAtMs: raw.lastFlushedAtMs?.toInt(),
  );
}

MediaRegionOptionDto fromFrbMediaRegionOption(frb_p4.MediaRegionOptionDto raw) {
  return MediaRegionOptionDto(
    regionId: raw.regionId,
    displayName: raw.displayName,
    latencyMs: raw.latencyMs,
    isHealthy: raw.isHealthy,
  );
}

MediaRegionStatusDto fromFrbMediaRegionStatus(frb_p4.MediaRegionStatusDto raw) {
  return MediaRegionStatusDto(
    preferredRegion: raw.preferredRegion,
    activeRegion: raw.activeRegion,
    failoverApplied: raw.failoverApplied,
    fallbackRegions: List<String>.unmodifiable(raw.fallbackRegions),
    availableRegions: raw.availableRegions.map(fromFrbMediaRegionOption).toList(),
  );
}

TransportDiagnosticsDto fromFrbTransportDiagnostics(frb_p4.TransportDiagnosticsDto raw) {
  return TransportDiagnosticsDto(
    activeTransport: raw.activeTransport,
    isUdpBlocked: raw.isUdpBlocked,
    quicFallbackMs: raw.quicFallbackMs?.toInt(),
    smartHeartbeatSecs: raw.smartHeartbeatSecs,
    isRelearningHeartbeat: raw.isRelearningHeartbeat,
    activeMediaRegion: raw.activeMediaRegion,
    preferredMediaRegion: raw.preferredMediaRegion,
    availableRegions: raw.availableRegions.map(fromFrbMediaRegionOption).toList(),
  );
}
