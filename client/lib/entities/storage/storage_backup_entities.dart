import 'package:chat_client/entities/storage/storage_management_entities.dart';

/// Local SQLite Encrypted VFS lifecycle state (`US-032`).
enum EncryptedDbStatus {
  loading,
  unencrypted,
  migrating,
  encrypted,
  keychainLocked,
  error,
}

/// Immutable state for Pure-Rust Encrypting SQLite VFS & in-place migration.
class EncryptedDbState {
  const EncryptedDbState({
    this.status = EncryptedDbStatus.unencrypted,
    this.migrationPercent = 0,
    this.encryptedPages = 0,
    this.totalPages = 0,
    this.messageCount = 0,
    this.fts5Preserved = true,
    this.isUnlocking = false,
    this.errorMessage,
  });

  final EncryptedDbStatus status;
  final int migrationPercent;
  final int encryptedPages;
  final int totalPages;
  final int messageCount;
  final bool fts5Preserved;
  final bool isUnlocking;
  final String? errorMessage;

  EncryptedDbState copyWith({
    EncryptedDbStatus? status,
    int? migrationPercent,
    int? encryptedPages,
    int? totalPages,
    int? messageCount,
    bool? fts5Preserved,
    bool? isUnlocking,
    String? errorMessage,
    bool clearError = false,
  }) {
    return EncryptedDbState(
      status: status ?? this.status,
      migrationPercent: migrationPercent ?? this.migrationPercent,
      encryptedPages: encryptedPages ?? this.encryptedPages,
      totalPages: totalPages ?? this.totalPages,
      messageCount: messageCount ?? this.messageCount,
      fts5Preserved: fts5Preserved ?? this.fts5Preserved,
      isUnlocking: isUnlocking ?? this.isUnlocking,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
    );
  }
}

/// Backup wizard operating mode.
enum BackupTransferMode {
  export,
  import,
}

/// Backup wizard progress phase.
enum BackupTransferPhase {
  idle,
  running,
  completed,
  error,
}

/// Passphrase strength rating with explicit text + icon semantics (never color alone).
enum PassphraseStrength {
  weak,
  medium,
  strong,
}

/// State for AEAD encrypted backup export & idempotent restore (`US-032`).
class BackupProgressState {
  const BackupProgressState({
    this.mode = BackupTransferMode.export,
    this.phase = BackupTransferPhase.idle,
    this.percent = 0,
    this.processedMessages = 0,
    this.totalMessages = 0,
    this.mergedCount = 0,
    this.deduplicatedCount = 0,
    this.tombstonesApplied = 0,
    this.filePath = '',
    this.errorMessage,
  });

  final BackupTransferMode mode;
  final BackupTransferPhase phase;
  final int percent;
  final int processedMessages;
  final int totalMessages;
  final int mergedCount;
  final int deduplicatedCount;
  final int tombstonesApplied;
  final String filePath;
  final String? errorMessage;

  BackupProgressState copyWith({
    BackupTransferMode? mode,
    BackupTransferPhase? phase,
    int? percent,
    int? processedMessages,
    int? totalMessages,
    int? mergedCount,
    int? deduplicatedCount,
    int? tombstonesApplied,
    String? filePath,
    String? errorMessage,
    bool clearError = false,
  }) {
    return BackupProgressState(
      mode: mode ?? this.mode,
      phase: phase ?? this.phase,
      percent: percent ?? this.percent,
      processedMessages: processedMessages ?? this.processedMessages,
      totalMessages: totalMessages ?? this.totalMessages,
      mergedCount: mergedCount ?? this.mergedCount,
      deduplicatedCount: deduplicatedCount ?? this.deduplicatedCount,
      tombstonesApplied: tombstonesApplied ?? this.tombstonesApplied,
      filePath: filePath ?? this.filePath,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
    );
  }

  static PassphraseStrength evaluateStrength(String passphrase) {
    if (passphrase.length < 10) return PassphraseStrength.weak;
    final hasUpper = passphrase.contains(RegExp(r'[A-Z]'));
    final hasLower = passphrase.contains(RegExp(r'[a-z]'));
    final hasDigit = passphrase.contains(RegExp(r'[0-9]'));
    final hasSymbol = passphrase.contains(RegExp(r'[^A-Za-z0-9]'));
    final classes = <bool>[hasUpper, hasLower, hasDigit, hasSymbol].where((v) => v).length;
    if (passphrase.length >= 14 && classes >= 3) {
      return PassphraseStrength.strong;
    }
    return PassphraseStrength.medium;
  }
}

/// Device role during LAN QR resumable history transfer.
enum LanTransferRole {
  sender,
  receiver,
}

/// Lifecycle phases for LAN QR resumable transfer including `60%` interruption & rollback.
enum LanTransferPhase {
  idle,
  preparing,
  awaitingSasConfirm,
  transferring,
  interrupted,
  rollingBack,
  completed,
  error,
}

/// Immutable state for `LanQrTransferPage` (`US-032`).
class LanTransferSessionState {
  const LanTransferSessionState({
    this.role = LanTransferRole.sender,
    this.phase = LanTransferPhase.idle,
    this.pairingUri = '',
    this.qrMatrixSize = 0,
    this.qrModules = const <bool>[],
    this.sasCode = '',
    this.percent = 0,
    this.doneChunks = 0,
    this.totalChunks = 0,
    this.bytesPerSec = 0,
    this.autoReconnecting = false,
    this.existingDbIntact = true,
    this.mergedMessages = 0,
    this.deduplicatedMessages = 0,
    this.tombstonesApplied = 0,
    this.errorMessage,
  });

  final LanTransferRole role;
  final LanTransferPhase phase;
  final String pairingUri;
  final int qrMatrixSize;
  final List<bool> qrModules;
  final String sasCode;
  final int percent;
  final int doneChunks;
  final int totalChunks;
  final int bytesPerSec;
  final bool autoReconnecting;
  final bool existingDbIntact;
  final int mergedMessages;
  final int deduplicatedMessages;
  final int tombstonesApplied;
  final String? errorMessage;

  LanTransferSessionState copyWith({
    LanTransferRole? role,
    LanTransferPhase? phase,
    String? pairingUri,
    int? qrMatrixSize,
    List<bool>? qrModules,
    String? sasCode,
    int? percent,
    int? doneChunks,
    int? totalChunks,
    int? bytesPerSec,
    bool? autoReconnecting,
    bool? existingDbIntact,
    int? mergedMessages,
    int? deduplicatedMessages,
    int? tombstonesApplied,
    String? errorMessage,
    bool clearError = false,
  }) {
    return LanTransferSessionState(
      role: role ?? this.role,
      phase: phase ?? this.phase,
      pairingUri: pairingUri ?? this.pairingUri,
      qrMatrixSize: qrMatrixSize ?? this.qrMatrixSize,
      qrModules: qrModules ?? this.qrModules,
      sasCode: sasCode ?? this.sasCode,
      percent: percent ?? this.percent,
      doneChunks: doneChunks ?? this.doneChunks,
      totalChunks: totalChunks ?? this.totalChunks,
      bytesPerSec: bytesPerSec ?? this.bytesPerSec,
      autoReconnecting: autoReconnecting ?? this.autoReconnecting,
      existingDbIntact: existingDbIntact ?? this.existingDbIntact,
      mergedMessages: mergedMessages ?? this.mergedMessages,
      deduplicatedMessages: deduplicatedMessages ?? this.deduplicatedMessages,
      tombstonesApplied: tombstonesApplied ?? this.tombstonesApplied,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
    );
  }
}

/// Mandatory `< 50 MiB` low-storage threshold (`US-031` AC#3).
const int kLowStorageThresholdBytes = 50 * 1024 * 1024;

/// Device storage pressure & LRU media cache health state (`US-031` AC#3, `S-Phase 1`).
class StorageHealthState {
  const StorageHealthState({
    this.freeBytes = 512 * 1024 * 1024,
    this.thresholdBytes = kLowStorageThresholdBytes,
    this.reclaimableMediaBytes = 0,
    this.autoEvictedBytes = 0,
    this.lastFreedBytes = 0,
    this.isLoading = false,
    this.isClearing = false,
    this.textMessagesPreserved = true,
    this.errorMessage,
    this.alertLevel,
    this.probeSource,
    this.breakdown,
    this.dismissedInfoUntilMs,
  });

  final int freeBytes;
  final int thresholdBytes;
  final int reclaimableMediaBytes;
  final int autoEvictedBytes;
  final int lastFreedBytes;
  final bool isLoading;
  final bool isClearing;
  final bool textMessagesPreserved;
  final String? errorMessage;
  final StorageAlertLevel? alertLevel;
  final String? probeSource;
  final StorageBreakdown? breakdown;
  final int? dismissedInfoUntilMs;

  bool get isLowStorage => freeBytes < thresholdBytes;

  /// Resolves the active 3-tier warning level from explicit `core-sdk` [alertLevel] or [freeBytes].
  StorageAlertLevel get effectiveAlertLevel {
    final explicit = alertLevel;
    if (explicit != null) return explicit;
    if (freeBytes < thresholdBytes) return StorageAlertLevel.critical;
    if (freeBytes < kStorageWarningThresholdBytes) return StorageAlertLevel.warning;
    if (freeBytes < kStorageInfoThresholdBytes) return StorageAlertLevel.info;
    return StorageAlertLevel.none;
  }

  bool get isFallbackProbe => probeSource?.trim().toUpperCase() == 'FALLBACK';

  bool isInfoAlertDismissed(int nowMs) =>
      dismissedInfoUntilMs != null && nowMs < dismissedInfoUntilMs!;

  double get freeMb => freeBytes / (1024 * 1024);

  double get reclaimableMb => reclaimableMediaBytes / (1024 * 1024);

  double get autoEvictedMb => autoEvictedBytes / (1024 * 1024);

  double get lastFreedMb => lastFreedBytes / (1024 * 1024);

  StorageHealthState copyWith({
    int? freeBytes,
    int? thresholdBytes,
    int? reclaimableMediaBytes,
    int? autoEvictedBytes,
    int? lastFreedBytes,
    bool? isLoading,
    bool? isClearing,
    bool? textMessagesPreserved,
    String? errorMessage,
    bool clearError = false,
    StorageAlertLevel? alertLevel,
    bool clearAlertLevel = false,
    String? probeSource,
    StorageBreakdown? breakdown,
    int? dismissedInfoUntilMs,
    bool clearDismissedInfo = false,
  }) {
    return StorageHealthState(
      freeBytes: freeBytes ?? this.freeBytes,
      thresholdBytes: thresholdBytes ?? this.thresholdBytes,
      reclaimableMediaBytes: reclaimableMediaBytes ?? this.reclaimableMediaBytes,
      autoEvictedBytes: autoEvictedBytes ?? this.autoEvictedBytes,
      lastFreedBytes: lastFreedBytes ?? this.lastFreedBytes,
      isLoading: isLoading ?? this.isLoading,
      isClearing: isClearing ?? this.isClearing,
      textMessagesPreserved: textMessagesPreserved ?? this.textMessagesPreserved,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
      alertLevel: clearAlertLevel ? null : (alertLevel ?? this.alertLevel),
      probeSource: probeSource ?? this.probeSource,
      breakdown: breakdown ?? this.breakdown,
      dismissedInfoUntilMs:
          clearDismissedInfo ? null : (dismissedInfoUntilMs ?? this.dismissedInfoUntilMs),
    );
  }
}
