import 'dart:async';

import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Controller managing Pure-Rust Encrypting SQLite VFS status, in-place migration, and unlock.
final encryptedDbControllerProvider = NotifierProvider<EncryptedDbController, EncryptedDbState>(
  EncryptedDbController.new,
);

class EncryptedDbController extends Notifier<EncryptedDbState> {
  StreamSubscription<EncryptedDbState>? _migrationSub;

  @override
  EncryptedDbState build() {
    ref.onDispose(() {
      unawaited(_migrationSub?.cancel());
    });
    unawaited(Future<void>.microtask(refresh));
    return const EncryptedDbState(status: EncryptedDbStatus.loading);
  }

  Future<void> refresh() async {
    state = state.copyWith(status: EncryptedDbStatus.loading, clearError: true);
    try {
      final loaded = await ref.read(storageBackupGatewayProvider).getEncryptedDbStatus();
      if (!ref.mounted) return;
      state = loaded;
    } on UnimplementedError {
      if (!ref.mounted) return;
      state = const EncryptedDbState();
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        status: EncryptedDbStatus.error,
        errorMessage: resolveCoreErrorMessage(error),
      );
    }
  }

  Future<void> startEncryptInPlace() async {
    if (state.status == EncryptedDbStatus.migrating ||
        state.status == EncryptedDbStatus.encrypted) {
      return;
    }
    await _migrationSub?.cancel();
    state = state.copyWith(
      status: EncryptedDbStatus.migrating,
      migrationPercent: 0,
      clearError: true,
    );
    final stream = ref.read(storageBackupGatewayProvider).migrateDbEncryptInPlace();
    final completer = Completer<void>();
    _migrationSub = stream.listen(
      (update) {
        if (ref.mounted) {
          state = update;
        }
      },
      onError: (Object error) {
        if (ref.mounted) {
          state = state.copyWith(
            status: EncryptedDbStatus.error,
            errorMessage: resolveCoreErrorMessage(error),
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

  Future<bool> unlockDatabase({String? recoveryPassphrase}) async {
    if (state.isUnlocking) return false;
    state = state.copyWith(isUnlocking: true, clearError: true);
    try {
      final unlocked = await ref
          .read(storageBackupGatewayProvider)
          .unlockEncryptedDb(recoveryPassphrase: recoveryPassphrase);
      if (!ref.mounted) return false;
      state = unlocked.copyWith(isUnlocking: false);
      return unlocked.status == EncryptedDbStatus.encrypted;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = state.copyWith(
        isUnlocking: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
      return false;
    }
  }
}
