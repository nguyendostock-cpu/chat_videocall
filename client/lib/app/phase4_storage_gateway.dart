import 'dart:async';

import 'package:chat_client/entities/e2ee/e2ee_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/shared/sdk/sdk_phase4_interface.dart';

/// FSD Layer 6 (`app`) adapter wiring [StorageBackupGateway] to `core-sdk` FRB v2 (`WP-40`).
class FrbStorageBackupGateway implements StorageBackupGateway {
  FrbStorageBackupGateway(this._sdk);

  final ChatPhase4Sdk _sdk;
  String _activeLanSessionId = '';
  String _activeLanQrPayload = '';
  LanTransferRole _activeLanRole = LanTransferRole.sender;

  @override
  Future<EncryptedDbState> getEncryptedDbStatus() async {
    final dto = await _sdk.getLocalDbEncryptionStatus();
    return _mapDbStatus(dto);
  }

  @override
  Stream<EncryptedDbState> migrateDbEncryptInPlace() {
    return _emitStream((emit) async {
      emit(const EncryptedDbState(status: EncryptedDbStatus.migrating, migrationPercent: 20));
      final report = await _sdk.enableEncryptedDb();
      final updated = await _sdk.getLocalDbEncryptionStatus();
      emit(
        _mapDbStatus(updated).copyWith(
          status: report.integrityOk ? EncryptedDbStatus.encrypted : EncryptedDbStatus.error,
          migrationPercent: 100,
          encryptedPages: report.pagesEncrypted,
          totalPages: report.totalPages,
          fts5Preserved: report.integrityOk,
        ),
      );
    });
  }

  @override
  Future<EncryptedDbState> unlockEncryptedDb({String? recoveryPassphrase}) async {
    final dto = await _sdk.unlockEncryptedDb(recoveryPassphrase: recoveryPassphrase);
    return _mapDbStatus(dto);
  }

  @override
  Stream<BackupProgressState> exportEncryptedBackup({
    required String outputPath,
    required String passphrase,
  }) {
    return _emitStream((emit) async {
      emit(
        BackupProgressState(
          phase: BackupTransferPhase.running,
          percent: 25,
          filePath: outputPath,
        ),
      );
      final report = await _sdk.exportEncryptedBackup(destPath: outputPath, passphrase: passphrase);
      emit(
        BackupProgressState(
          phase: BackupTransferPhase.completed,
          percent: 100,
          processedMessages: report.messageCount,
          totalMessages: report.messageCount,
          filePath: report.archivePath,
        ),
      );
    });
  }

  @override
  Stream<BackupProgressState> importEncryptedBackup({
    required String inputPath,
    required String passphrase,
  }) {
    return _emitStream((emit) async {
      emit(
        BackupProgressState(
          mode: BackupTransferMode.import,
          phase: BackupTransferPhase.running,
          percent: 25,
          filePath: inputPath,
        ),
      );
      final report = await _sdk.importEncryptedBackup(srcPath: inputPath, passphrase: passphrase);
      final processed = report.importedMessages + report.deduplicatedMessages;
      emit(
        BackupProgressState(
          mode: BackupTransferMode.import,
          phase: BackupTransferPhase.completed,
          percent: 100,
          processedMessages: processed,
          totalMessages: processed,
          mergedCount: report.importedMessages,
          deduplicatedCount: report.deduplicatedMessages,
          tombstonesApplied: report.tombstonesApplied,
          filePath: inputPath,
        ),
      );
    });
  }

  @override
  Future<LanTransferSessionState> startLanTransferSender() async {
    final session = await _sdk.lanTransferStartSender();
    _activeLanSessionId = session.sessionId;
    _activeLanQrPayload = session.qrPayload;
    _activeLanRole = LanTransferRole.sender;
    final qr = QrMatrixView.deterministic(session.qrPayload);
    return LanTransferSessionState(
      phase: LanTransferPhase.awaitingSasConfirm,
      pairingUri: session.qrPayload,
      qrMatrixSize: qr.size,
      qrModules: qr.modules,
      sasCode: session.sasCode,
      totalChunks: session.totalChunks,
    );
  }

  @override
  Future<LanTransferSessionState> getLanTransferSenderStatus() async {
    final progress = await _sdk.lanTransferGetSenderStatus();
    return _mapLanSenderStatus(progress);
  }

  @override
  Future<LanTransferSessionState> connectLanTransferReceiver({required String pairingUri}) async {
    final session = await _sdk.lanTransferPrepareReceiver(qrPayload: pairingUri);
    _activeLanSessionId = session.sessionId;
    _activeLanQrPayload = session.qrPayload;
    _activeLanRole = LanTransferRole.receiver;
    final qr = QrMatrixView.deterministic(session.qrPayload);
    return LanTransferSessionState(
      role: LanTransferRole.receiver,
      phase: LanTransferPhase.awaitingSasConfirm,
      pairingUri: session.qrPayload,
      qrMatrixSize: qr.size,
      qrModules: qr.modules,
      sasCode: session.sasCode,
      totalChunks: session.totalChunks,
    );
  }

  @override
  Stream<LanTransferSessionState> confirmLanSasAndTransfer({required bool accepted}) {
    return _emitStream((emit) async {
      if (!accepted) {
        await _sdk.lanTransferCancel(sessionId: _activeLanSessionId);
        emit(
          LanTransferSessionState(
            role: _activeLanRole,
            phase: LanTransferPhase.error,
            pairingUri: _activeLanQrPayload,
          ),
        );
        return;
      }
      if (_activeLanRole == LanTransferRole.sender) {
        final progress = await _sdk.lanTransferGetSenderStatus();
        emit(_mapLanSenderStatus(progress));
        return;
      }
      emit(
        LanTransferSessionState(
          role: _activeLanRole,
          phase: LanTransferPhase.transferring,
          pairingUri: _activeLanQrPayload,
          percent: 10,
        ),
      );
      final progress = await _sdk.lanTransferStartReceiver(qrPayload: _activeLanQrPayload);
      emit(_mapLanProgress(progress));
    });
  }

  @override
  Stream<LanTransferSessionState> resumeLanTransfer({required int fromChunk}) {
    return _emitStream((emit) async {
      emit(
        LanTransferSessionState(
          role: _activeLanRole,
          phase: LanTransferPhase.transferring,
          pairingUri: _activeLanQrPayload,
          doneChunks: fromChunk,
          autoReconnecting: true,
        ),
      );
      final progress = await _sdk.lanTransferResume(
        sessionId: _activeLanSessionId,
        qrPayload: _activeLanQrPayload,
      );
      emit(_mapLanProgress(progress));
    });
  }

  @override
  Future<LanTransferSessionState> cancelAndRollbackLanTransfer() async {
    await _sdk.lanTransferCancel(sessionId: _activeLanSessionId);
    _activeLanSessionId = '';
    _activeLanQrPayload = '';
    return LanTransferSessionState(role: _activeLanRole, phase: LanTransferPhase.completed);
  }

  @override
  Future<StorageHealthState> getStorageHealth() async {
    final dto = await _sdk.getStorageHealth();
    return _mapStorageHealth(dto);
  }

  @override
  Future<StorageHealthState> evictMediaCacheLru() async {
    final dto = await _sdk.evictMediaCacheForLowStorage();
    return _mapStorageHealth(dto);
  }

  Stream<T> _emitStream<T>(Future<void> Function(void Function(T) emit) runner) {
    late final StreamController<T> controller;
    controller = StreamController<T>(
      onListen: () {
        unawaited(_driveStream(controller, runner));
      },
    );
    return _ZoneSafeStream<T>(controller.stream);
  }

  Future<void> _driveStream<T>(
    StreamController<T> controller,
    Future<void> Function(void Function(T) emit) runner,
  ) async {
    try {
      await runner((value) {
        if (!controller.isClosed) controller.add(value);
      });
    } catch (error, stackTrace) {
      if (!controller.isClosed) controller.addError(error, stackTrace);
    } finally {
      if (!controller.isClosed) await controller.close();
    }
  }

  EncryptedDbState _mapDbStatus(DbEncryptionStatusDto dto) {
    final status = dto.isLocked
        ? EncryptedDbStatus.keychainLocked
        : (dto.isEncrypted ? EncryptedDbStatus.encrypted : EncryptedDbStatus.unencrypted);
    return EncryptedDbState(
      status: status,
      migrationPercent: dto.isEncrypted ? 100 : 0,
      messageCount: dto.messageCount,
      fts5Preserved: dto.keymetaVerified || !dto.isEncrypted,
    );
  }

  LanTransferSessionState _mapLanSenderStatus(LanTransferProgressDto dto) {
    final upper = dto.state.toUpperCase();
    final percent = dto.totalChunks > 0
        ? ((dto.completedChunks * 100) ~/ dto.totalChunks).clamp(0, 100)
        : (upper == 'COMPLETED' ? 100 : 0);
    final phase = switch (upper) {
      'WAITING_FOR_PEER' || 'PAIRED' => LanTransferPhase.awaitingSasConfirm,
      'IN_PROGRESS' => LanTransferPhase.transferring,
      'COMPLETED' || 'CANCELED' => LanTransferPhase.completed,
      'PAUSED' => LanTransferPhase.interrupted,
      'FAILED' => LanTransferPhase.error,
      _ => LanTransferPhase.awaitingSasConfirm,
    };
    final qr =
        _activeLanQrPayload.isNotEmpty ? QrMatrixView.deterministic(_activeLanQrPayload) : null;
    return LanTransferSessionState(
      phase: phase,
      pairingUri: _activeLanQrPayload,
      qrMatrixSize: qr?.size ?? 0,
      qrModules: qr?.modules ?? const <bool>[],
      sasCode: dto.sasCode,
      percent: percent,
      doneChunks: dto.completedChunks,
      totalChunks: dto.totalChunks,
      mergedMessages: dto.mergedMessages,
      deduplicatedMessages: dto.deduplicatedMessages,
      tombstonesApplied: dto.tombstonesApplied,
    );
  }

  LanTransferSessionState _mapLanProgress(LanTransferProgressDto dto) {
    final percent =
        dto.totalChunks > 0 ? ((dto.completedChunks * 100) ~/ dto.totalChunks).clamp(0, 100) : 100;
    final phase = switch (dto.state.toUpperCase()) {
      'COMPLETED' => LanTransferPhase.completed,
      'PAUSED' => LanTransferPhase.interrupted,
      'FAILED' => LanTransferPhase.error,
      'CANCELED' => LanTransferPhase.completed,
      _ => LanTransferPhase.transferring,
    };
    return LanTransferSessionState(
      role: dto.direction == 'LAN_SEND' ? LanTransferRole.sender : LanTransferRole.receiver,
      phase: phase,
      pairingUri: _activeLanQrPayload,
      sasCode: dto.sasCode,
      percent: percent,
      doneChunks: dto.completedChunks,
      totalChunks: dto.totalChunks,
      mergedMessages: dto.mergedMessages,
      deduplicatedMessages: dto.deduplicatedMessages,
      tombstonesApplied: dto.tombstonesApplied,
    );
  }

  StorageHealthState _mapStorageHealth(StoragePressureReportDto dto) {
    return StorageHealthState(
      freeBytes: dto.availableBytes,
      thresholdBytes: dto.thresholdBytes,
      reclaimableMediaBytes: dto.remainingCacheBytes,
      autoEvictedBytes: dto.freedBytes,
      lastFreedBytes: dto.freedBytes,
      textMessagesPreserved: dto.textMessagesPreserved,
    );
  }
}

class _ZoneSafeStream<T> extends Stream<T> {
  _ZoneSafeStream(this._inner);

  final Stream<T> _inner;

  @override
  StreamSubscription<T> listen(
    void Function(T event)? onData, {
    Function? onError,
    void Function()? onDone,
    bool? cancelOnError,
  }) {
    return _ZoneSafeSubscription<T>(
      _inner.listen(onData, onError: onError, onDone: onDone, cancelOnError: cancelOnError),
    );
  }
}

class _ZoneSafeSubscription<T> implements StreamSubscription<T> {
  _ZoneSafeSubscription(this._inner);

  final StreamSubscription<T> _inner;

  @override
  Future<void> cancel() async => _inner.cancel();

  @override
  void onData(void Function(T data)? handleData) => _inner.onData(handleData);

  @override
  void onError(Function? handleError) => _inner.onError(handleError);

  @override
  void onDone(void Function()? handleDone) => _inner.onDone(handleDone);

  @override
  void pause([Future<void>? resumeSignal]) => _inner.pause(resumeSignal);

  @override
  void resume() => _inner.resume();

  @override
  bool get isPaused => _inner.isPaused;

  @override
  Future<E> asFuture<E>([E? futureValue]) => _inner.asFuture<E>(futureValue);
}
