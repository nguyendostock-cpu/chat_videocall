import 'dart:async';

import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Controller for AEAD encrypted local backup export & idempotent restore (`US-032`).
final backupTransferControllerProvider =
    NotifierProvider<BackupTransferController, BackupProgressState>(
  BackupTransferController.new,
);

class BackupTransferController extends Notifier<BackupProgressState> {
  StreamSubscription<BackupProgressState>? _transferSub;

  @override
  BackupProgressState build() {
    ref.onDispose(() {
      unawaited(_transferSub?.cancel());
    });
    return const BackupProgressState();
  }

  void setMode(BackupTransferMode mode) {
    if (state.phase == BackupTransferPhase.running) return;
    state = BackupProgressState(mode: mode, filePath: state.filePath);
  }

  void setFilePath(String path) {
    if (state.phase == BackupTransferPhase.running) return;
    state = state.copyWith(filePath: path.trim(), clearError: true);
  }

  Future<void> startExport({
    required String outputPath,
    required String passphrase,
  }) async {
    if (state.phase == BackupTransferPhase.running) return;
    final gateway = ref.read(storageBackupGatewayProvider);
    await _runBackupStream(
      mode: BackupTransferMode.export,
      filePath: outputPath,
      stream: gateway.exportEncryptedBackup(outputPath: outputPath, passphrase: passphrase),
    );
  }

  Future<void> startImport({
    required String inputPath,
    required String passphrase,
  }) async {
    if (state.phase == BackupTransferPhase.running) return;
    final gateway = ref.read(storageBackupGatewayProvider);
    await _runBackupStream(
      mode: BackupTransferMode.import,
      filePath: inputPath,
      stream: gateway.importEncryptedBackup(inputPath: inputPath, passphrase: passphrase),
    );
  }

  Future<void> _runBackupStream({
    required BackupTransferMode mode,
    required String filePath,
    required Stream<BackupProgressState> stream,
  }) async {
    await _transferSub?.cancel();
    state = BackupProgressState(
      mode: mode,
      phase: BackupTransferPhase.running,
      filePath: filePath,
    );
    final completer = Completer<void>();
    _transferSub = stream.listen(
      (progress) {
        if (ref.mounted) state = progress;
      },
      onError: (Object error) {
        if (ref.mounted) {
          final isBadAuth = error is CoreError && error.code == CoreErrorCode.unauthenticated;
          state = state.copyWith(
            phase: BackupTransferPhase.error,
            errorMessage: isBadAuth
                ? L10nKeys.resolve(L10nKeys.backupInvalidPassphrase)
                : resolveCoreErrorMessage(error),
          );
        }
        if (!completer.isCompleted) completer.complete();
      },
      onDone: () {
        if (!completer.isCompleted) completer.complete();
      },
    );
    await completer.future;
  }
}

/// Controller for resumable LAN QR history transfer including `60%` interruption & clean rollback.
final lanTransferControllerProvider =
    NotifierProvider<LanTransferController, LanTransferSessionState>(
  LanTransferController.new,
);

class LanTransferController extends Notifier<LanTransferSessionState> {
  StreamSubscription<LanTransferSessionState>? _lanSub;

  @override
  LanTransferSessionState build() {
    ref.onDispose(() {
      unawaited(_lanSub?.cancel());
    });
    return const LanTransferSessionState();
  }

  Future<void> startSender() async {
    await _lanSub?.cancel();
    state = const LanTransferSessionState(
      phase: LanTransferPhase.preparing,
    );
    try {
      final prepared = await ref.read(storageBackupGatewayProvider).startLanTransferSender();
      if (!ref.mounted) return;
      state = prepared;
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        phase: LanTransferPhase.error,
        errorMessage: resolveCoreErrorMessage(error),
      );
    }
  }

  Future<void> connectReceiver(String pairingUri) async {
    await _lanSub?.cancel();
    state = LanTransferSessionState(
      role: LanTransferRole.receiver,
      phase: LanTransferPhase.preparing,
      pairingUri: pairingUri.trim(),
    );
    try {
      final connected = await ref
          .read(storageBackupGatewayProvider)
          .connectLanTransferReceiver(pairingUri: pairingUri.trim());
      if (!ref.mounted) return;
      state = connected;
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        phase: LanTransferPhase.error,
        errorMessage: resolveCoreErrorMessage(error),
      );
    }
  }

  Future<void> confirmSas({required bool accepted}) async {
    if (!accepted) {
      await _consumeLanStream(
        ref.read(storageBackupGatewayProvider).confirmLanSasAndTransfer(accepted: false),
        fallbackError: L10nKeys.resolve(L10nKeys.lanTransferSasMismatch),
      );
      if (ref.mounted && state.phase != LanTransferPhase.error) {
        state = state.copyWith(
          phase: LanTransferPhase.error,
          errorMessage: L10nKeys.resolve(L10nKeys.lanTransferSasMismatch),
        );
      }
      return;
    }
    await _consumeLanStream(
      ref.read(storageBackupGatewayProvider).confirmLanSasAndTransfer(accepted: true),
    );
  }

  /// Resumes an interrupted LAN transfer cleanly from the last committed checkpoint (e.g. `60%`).
  Future<void> resumeFromCheckpoint() async {
    if (state.phase != LanTransferPhase.interrupted) return;
    await _consumeLanStream(
      ref.read(storageBackupGatewayProvider).resumeLanTransfer(fromChunk: state.doneChunks),
    );
  }

  /// Cancels an interrupted/active LAN transfer and cleans temporary staging with intact local DB.
  Future<void> cancelAndRollback() async {
    await _lanSub?.cancel();
    state = state.copyWith(phase: LanTransferPhase.rollingBack, clearError: true);
    try {
      final rolledBack =
          await ref.read(storageBackupGatewayProvider).cancelAndRollbackLanTransfer();
      if (!ref.mounted) return;
      state = rolledBack.copyWith(existingDbIntact: true);
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        phase: LanTransferPhase.error,
        existingDbIntact: true,
        errorMessage: resolveCoreErrorMessage(error),
      );
    }
  }

  Future<void> _consumeLanStream(
    Stream<LanTransferSessionState> stream, {
    String? fallbackError,
  }) async {
    await _lanSub?.cancel();
    final completer = Completer<void>();
    _lanSub = stream.listen(
      (next) {
        if (ref.mounted) state = next;
      },
      onError: (Object error) {
        if (ref.mounted) {
          state = state.copyWith(
            phase: LanTransferPhase.error,
            errorMessage: fallbackError ?? resolveCoreErrorMessage(error),
          );
        }
        if (!completer.isCompleted) completer.complete();
      },
      onDone: () {
        if (!completer.isCompleted) completer.complete();
      },
    );
    await completer.future;
  }
}
