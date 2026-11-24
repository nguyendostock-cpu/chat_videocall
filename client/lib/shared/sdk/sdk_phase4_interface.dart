import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_phase4_types.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

export 'package:chat_client/shared/sdk/sdk_phase4_types.dart';

/// Phase 4 SDK interface (`US-031`..`US-033`, `US-043`..`US-045`, `CLOSE_PRODUCER`) implemented
/// by [FrbChatCoreSdk] without breaking existing Phase 1–3 [ChatCoreSdk] mocks (`WP-40`).
abstract interface class ChatPhase4Sdk {
  // 1. Encrypted VFS & Low Storage (< 50 MiB)
  Future<DbEncryptionStatusDto> getLocalDbEncryptionStatus();
  Future<DbEncryptionMigrationReportDto> enableEncryptedDb({String? keyHex});
  Future<DbEncryptionStatusDto> unlockEncryptedDb({String? recoveryPassphrase});
  Future<bool> verifyLocalDbIntegrity();
  Future<StoragePressureReportDto> checkStoragePressure(int availableBytes);
  Future<StoragePressureReportDto> getStorageHealth();
  Future<StoragePressureReportDto> evictMediaCacheForLowStorage();

  // 2. AEAD Backup & LAN QR Resumable Transfer
  Future<BackupExportReportDto> exportEncryptedBackup({
    required String destPath,
    required String passphrase,
  });
  Future<BackupImportReportDto> importEncryptedBackup({
    required String srcPath,
    required String passphrase,
  });
  Future<LanTransferSessionDto> lanTransferStartSender({int? bindPort});
  Future<LanTransferProgressDto> lanTransferGetSenderStatus();
  Future<LanTransferSessionDto> lanTransferPrepareReceiver({required String qrPayload});
  Future<LanTransferProgressDto> lanTransferStartReceiver({required String qrPayload});
  Future<LanTransferProgressDto> lanTransferResume({
    required String sessionId,
    required String qrPayload,
  });
  Future<void> lanTransferCancel({required String sessionId});

  // 3. E2EE, Safety Number 60 digits, Key Change, Desync, SFrame & iOS NSE Spool
  Future<E2eeDeviceKeysStatusDto> e2eeInitializeDeviceKeys({int oneTimePrekeyCount = 20});
  Future<ConversationE2eeStatusDto> e2eeSetConversationEnabled({
    required String conversationId,
    required bool enabled,
    required bool enableSframe,
  });
  Future<ConversationE2eeStatusDto> e2eeGetConversationStatus(String conversationId);
  Future<SafetyNumberDto> e2eeGetSafetyNumber({
    required String conversationId,
    required String peerUserId,
  });
  Future<SafetyNumberDto> e2eeMarkIdentityVerified({
    required String conversationId,
    required String peerUserId,
    String? fingerprintHex,
  });
  Future<void> e2eeAcknowledgeKeyChange({
    required String conversationId,
    required String peerUserId,
    String? peerDeviceId,
  });
  Future<bool> e2eeRecoverDesyncSession({
    required String conversationId,
    required String messageOrPeerId,
  });
  Future<SframeKeyMaterialDto> e2eeDeriveSframeKey({
    required String roomId,
    required String conversationId,
    required int epoch,
  });
  Future<NseSpoolIngestReportDto> ingestIosNseSpool({String? spoolDirPath});

  // 4. Zero-PII Telemetry Opt-in, Geo-Region & QUIC/Smart Heartbeat Diagnostics
  Future<void> setTelemetryOptIn(bool enabled);
  Future<TelemetryStatusDto> getTelemetryStatus();
  Future<String> getTelemetrySamplePreview();
  Future<int> flushTelemetryNow();
  Future<MediaRegionStatusDto> setPreferredMediaRegion(String? region);
  Future<TransportDiagnosticsDto> getTransportDiagnostics();

  // 5. SFU Mid-Call Producer Close (`CLOSE_PRODUCER`)
  Future<void> sfuCloseProducer({required String roomId, required String producerId});
}

/// Default fallback when [chatCoreSdkProvider] is overridden by a legacy Phase 1–3 mock.
class UnimplementedChatPhase4Sdk implements ChatPhase4Sdk {
  const UnimplementedChatPhase4Sdk();

  Never _unsupported(String method) {
    throw UnimplementedError('$method requires a ChatPhase4Sdk implementation.');
  }

  @override
  Future<DbEncryptionStatusDto> getLocalDbEncryptionStatus() async =>
      _unsupported('getLocalDbEncryptionStatus');

  @override
  Future<DbEncryptionMigrationReportDto> enableEncryptedDb({String? keyHex}) async =>
      _unsupported('enableEncryptedDb');

  @override
  Future<DbEncryptionStatusDto> unlockEncryptedDb({String? recoveryPassphrase}) async =>
      _unsupported('unlockEncryptedDb');

  @override
  Future<bool> verifyLocalDbIntegrity() async => _unsupported('verifyLocalDbIntegrity');

  @override
  Future<StoragePressureReportDto> checkStoragePressure(int availableBytes) async =>
      _unsupported('checkStoragePressure');

  @override
  Future<StoragePressureReportDto> getStorageHealth() async => _unsupported('getStorageHealth');

  @override
  Future<StoragePressureReportDto> evictMediaCacheForLowStorage() async =>
      _unsupported('evictMediaCacheForLowStorage');

  @override
  Future<BackupExportReportDto> exportEncryptedBackup({
    required String destPath,
    required String passphrase,
  }) async =>
      _unsupported('exportEncryptedBackup');

  @override
  Future<BackupImportReportDto> importEncryptedBackup({
    required String srcPath,
    required String passphrase,
  }) async =>
      _unsupported('importEncryptedBackup');

  @override
  Future<LanTransferSessionDto> lanTransferStartSender({int? bindPort}) async =>
      _unsupported('lanTransferStartSender');

  @override
  Future<LanTransferProgressDto> lanTransferGetSenderStatus() async =>
      _unsupported('lanTransferGetSenderStatus');

  @override
  Future<LanTransferSessionDto> lanTransferPrepareReceiver({required String qrPayload}) async =>
      _unsupported('lanTransferPrepareReceiver');

  @override
  Future<LanTransferProgressDto> lanTransferStartReceiver({required String qrPayload}) async =>
      _unsupported('lanTransferStartReceiver');

  @override
  Future<LanTransferProgressDto> lanTransferResume({
    required String sessionId,
    required String qrPayload,
  }) async =>
      _unsupported('lanTransferResume');

  @override
  Future<void> lanTransferCancel({required String sessionId}) async =>
      _unsupported('lanTransferCancel');

  @override
  Future<E2eeDeviceKeysStatusDto> e2eeInitializeDeviceKeys({int oneTimePrekeyCount = 20}) async =>
      _unsupported('e2eeInitializeDeviceKeys');

  @override
  Future<ConversationE2eeStatusDto> e2eeSetConversationEnabled({
    required String conversationId,
    required bool enabled,
    required bool enableSframe,
  }) async =>
      _unsupported('e2eeSetConversationEnabled');

  @override
  Future<ConversationE2eeStatusDto> e2eeGetConversationStatus(String conversationId) async =>
      _unsupported('e2eeGetConversationStatus');

  @override
  Future<SafetyNumberDto> e2eeGetSafetyNumber({
    required String conversationId,
    required String peerUserId,
  }) async =>
      _unsupported('e2eeGetSafetyNumber');

  @override
  Future<SafetyNumberDto> e2eeMarkIdentityVerified({
    required String conversationId,
    required String peerUserId,
    String? fingerprintHex,
  }) async =>
      _unsupported('e2eeMarkIdentityVerified');

  @override
  Future<void> e2eeAcknowledgeKeyChange({
    required String conversationId,
    required String peerUserId,
    String? peerDeviceId,
  }) async =>
      _unsupported('e2eeAcknowledgeKeyChange');

  @override
  Future<bool> e2eeRecoverDesyncSession({
    required String conversationId,
    required String messageOrPeerId,
  }) async =>
      _unsupported('e2eeRecoverDesyncSession');

  @override
  Future<SframeKeyMaterialDto> e2eeDeriveSframeKey({
    required String roomId,
    required String conversationId,
    required int epoch,
  }) async =>
      _unsupported('e2eeDeriveSframeKey');

  @override
  Future<NseSpoolIngestReportDto> ingestIosNseSpool({String? spoolDirPath}) async =>
      _unsupported('ingestIosNseSpool');

  @override
  Future<void> setTelemetryOptIn(bool enabled) async => _unsupported('setTelemetryOptIn');

  @override
  Future<TelemetryStatusDto> getTelemetryStatus() async => _unsupported('getTelemetryStatus');

  @override
  Future<String> getTelemetrySamplePreview() async => _unsupported('getTelemetrySamplePreview');

  @override
  Future<int> flushTelemetryNow() async => _unsupported('flushTelemetryNow');

  @override
  Future<MediaRegionStatusDto> setPreferredMediaRegion(String? region) async =>
      _unsupported('setPreferredMediaRegion');

  @override
  Future<TransportDiagnosticsDto> getTransportDiagnostics() async =>
      _unsupported('getTransportDiagnostics');

  @override
  Future<void> sfuCloseProducer({required String roomId, required String producerId}) async =>
      _unsupported('sfuCloseProducer');
}

/// Riverpod provider resolving [ChatPhase4Sdk] from [chatCoreSdkProvider] when supported.
final chatPhase4SdkProvider = Provider<ChatPhase4Sdk>((ref) {
  try {
    final coreSdk = ref.watch(chatCoreSdkProvider);
    if (coreSdk case final ChatPhase4Sdk phase4) {
      return phase4;
    }
  } on Object {
    // Fallback when chatCoreSdkProvider is not overridden in isolated widget tests.
  }
  return const UnimplementedChatPhase4Sdk();
});
