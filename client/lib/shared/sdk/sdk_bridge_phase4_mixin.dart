import 'package:chat_client/shared/sdk/sdk_bridge_phase4_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_phase4_types.dart';
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;

/// Phase 4 FRB v2 operations mixin for [FrbChatCoreSdk] (`WP-40`).
///
/// Only files inside `client/lib/shared/sdk/**` may import `src/rust/**`.
mixin FrbPhase4OperationsMixin {
  frb_gen.RustLibApi get frbApi;

  Future<T> guardFrbCall<T>(Future<T> Function() action);

  // 1. Encrypted VFS & Low Storage (< 50 MiB)

  Future<DbEncryptionStatusDto> getLocalDbEncryptionStatus() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4StorageGetLocalDbEncryptionStatus();
      return fromFrbDbEncryptionStatus(raw);
    });
  }

  Future<DbEncryptionMigrationReportDto> enableEncryptedDb({String? keyHex}) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4StorageEnableEncryptedDb(keyHex: keyHex);
      return fromFrbDbMigrationReport(raw);
    });
  }

  Future<DbEncryptionStatusDto> unlockEncryptedDb({String? recoveryPassphrase}) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4StorageUnlockEncryptedDb(
        recoveryPassphrase: recoveryPassphrase,
      );
      return fromFrbDbEncryptionStatus(raw);
    });
  }

  Future<bool> verifyLocalDbIntegrity() {
    return guardFrbCall(frbApi.crateApiPhase4StorageVerifyLocalDbIntegrity);
  }

  Future<StoragePressureReportDto> checkStoragePressure(int availableBytes) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4StorageCheckStoragePressure(
        availableBytes: BigInt.from(availableBytes),
      );
      return fromFrbStoragePressureReport(raw);
    });
  }

  Future<StoragePressureReportDto> getStorageHealth() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4StorageGetStorageHealth();
      return fromFrbStoragePressureReport(raw);
    });
  }

  Future<StoragePressureReportDto> evictMediaCacheForLowStorage() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4StorageEvictMediaCacheForLowStorage();
      return fromFrbStoragePressureReport(raw);
    });
  }

  // 2. AEAD Backup & LAN QR Resumable Transfer

  Future<BackupExportReportDto> exportEncryptedBackup({
    required String destPath,
    required String passphrase,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4BackupExportEncryptedBackup(
        destPath: destPath,
        passphrase: passphrase,
      );
      return fromFrbBackupExportReport(raw);
    });
  }

  Future<BackupImportReportDto> importEncryptedBackup({
    required String srcPath,
    required String passphrase,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4BackupImportEncryptedBackup(
        srcPath: srcPath,
        passphrase: passphrase,
      );
      return fromFrbBackupImportReport(raw);
    });
  }

  Future<LanTransferSessionDto> lanTransferStartSender({int? bindPort}) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4BackupLanTransferStartSender(bindPort: bindPort);
      return fromFrbLanTransferSession(raw);
    });
  }

  Future<LanTransferProgressDto> lanTransferGetSenderStatus() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4BackupLanTransferGetSenderStatus();
      return fromFrbLanTransferProgress(raw);
    });
  }

  Future<LanTransferSessionDto> lanTransferPrepareReceiver({required String qrPayload}) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4BackupLanTransferPrepareReceiver(qrPayload: qrPayload);
      return fromFrbLanTransferSession(raw);
    });
  }

  Future<LanTransferProgressDto> lanTransferStartReceiver({required String qrPayload}) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4BackupLanTransferStartReceiver(qrPayload: qrPayload);
      return fromFrbLanTransferProgress(raw);
    });
  }

  Future<LanTransferProgressDto> lanTransferResume({
    required String sessionId,
    required String qrPayload,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4BackupLanTransferResume(
        sessionId: sessionId,
        qrPayload: qrPayload,
      );
      return fromFrbLanTransferProgress(raw);
    });
  }

  Future<void> lanTransferCancel({required String sessionId}) {
    return guardFrbCall(() => frbApi.crateApiPhase4BackupLanTransferCancel(sessionId: sessionId));
  }

  // 3. E2EE, Safety Number 60 digits, Key Change, Desync, SFrame & iOS NSE Spool

  Future<E2eeDeviceKeysStatusDto> e2eeInitializeDeviceKeys({int oneTimePrekeyCount = 20}) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4E2EeE2EeInitializeDeviceKeys(
        oneTimePrekeyCount: oneTimePrekeyCount,
      );
      return fromFrbE2eeDeviceKeysStatus(raw);
    });
  }

  Future<ConversationE2eeStatusDto> e2eeSetConversationEnabled({
    required String conversationId,
    required bool enabled,
    required bool enableSframe,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4E2EeE2EeSetConversationEnabled(
        convId: conversationId,
        enabled: enabled,
        enableSframe: enableSframe,
      );
      return fromFrbConversationE2eeStatus(raw);
    });
  }

  Future<ConversationE2eeStatusDto> e2eeGetConversationStatus(String conversationId) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4E2EeE2EeGetConversationStatus(convId: conversationId);
      return fromFrbConversationE2eeStatus(raw);
    });
  }

  Future<SafetyNumberDto> e2eeGetSafetyNumber({
    required String conversationId,
    required String peerUserId,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4E2EeE2EeGetSafetyNumber(
        convId: conversationId,
        peerUserId: peerUserId,
      );
      return fromFrbSafetyNumber(raw);
    });
  }

  Future<SafetyNumberDto> e2eeMarkIdentityVerified({
    required String conversationId,
    required String peerUserId,
    String? fingerprintHex,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4E2EeE2EeMarkIdentityVerified(
        convId: conversationId,
        peerUserId: peerUserId,
        fingerprintHex: fingerprintHex,
      );
      return fromFrbSafetyNumber(raw);
    });
  }

  Future<void> e2eeAcknowledgeKeyChange({
    required String conversationId,
    required String peerUserId,
    String? peerDeviceId,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiPhase4E2EeE2EeAcknowledgeKeyChange(
        convId: conversationId,
        peerUserId: peerUserId,
        peerDeviceId: peerDeviceId,
      ),
    );
  }

  Future<bool> e2eeRecoverDesyncSession({
    required String conversationId,
    required String messageOrPeerId,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiPhase4E2EeE2EeRecoverDesyncSession(
        convId: conversationId,
        messageOrPeerId: messageOrPeerId,
      ),
    );
  }

  Future<SframeKeyMaterialDto> e2eeDeriveSframeKey({
    required String roomId,
    required String conversationId,
    required int epoch,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4E2EeE2EeDeriveSframeKey(
        roomId: roomId,
        convId: conversationId,
        epoch: epoch,
      );
      return fromFrbSframeKeyMaterial(raw);
    });
  }

  Future<NseSpoolIngestReportDto> ingestIosNseSpool({String? spoolDirPath}) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4E2EeIngestIosNseSpool(spoolDirPath: spoolDirPath);
      return fromFrbNseSpoolIngestReport(raw);
    });
  }

  // 4. Zero-PII Telemetry Opt-in, Geo-Region & QUIC/Smart Heartbeat Diagnostics

  Future<void> setTelemetryOptIn(bool enabled) {
    return guardFrbCall(() => frbApi.crateApiPhase4TelemetrySetTelemetryOptIn(enabled: enabled));
  }

  Future<TelemetryStatusDto> getTelemetryStatus() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4TelemetryGetTelemetryStatus();
      return fromFrbTelemetryStatus(raw);
    });
  }

  Future<String> getTelemetrySamplePreview() {
    return guardFrbCall(frbApi.crateApiPhase4TelemetryGetTelemetrySamplePreview);
  }

  Future<int> flushTelemetryNow() {
    return guardFrbCall(frbApi.crateApiPhase4TelemetryFlushTelemetryNow);
  }

  Future<MediaRegionStatusDto> setPreferredMediaRegion(String? region) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4TelemetrySetPreferredMediaRegion(region: region);
      return fromFrbMediaRegionStatus(raw);
    });
  }

  Future<TransportDiagnosticsDto> getTransportDiagnostics() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiPhase4TelemetryGetTransportDiagnostics();
      return fromFrbTransportDiagnostics(raw);
    });
  }

  // 5. SFU Mid-Call Producer Close (`CLOSE_PRODUCER`)

  Future<void> sfuCloseProducer({required String roomId, required String producerId}) {
    return guardFrbCall(
      () => frbApi.crateApiCallsSfuCloseProducer(roomId: roomId, producerId: producerId),
    );
  }
}
