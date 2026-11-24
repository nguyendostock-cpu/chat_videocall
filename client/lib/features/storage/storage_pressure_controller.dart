import 'dart:async';

import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Controller tracking `< 50 MB` device storage pressure and quick LRU media cache cleanup.
final storagePressureControllerProvider =
    NotifierProvider<StoragePressureController, StorageHealthState>(
  StoragePressureController.new,
);

class StoragePressureController extends Notifier<StorageHealthState> {
  @override
  StorageHealthState build() {
    unawaited(Future<void>.microtask(refresh));
    return const StorageHealthState();
  }

  Future<void> refresh() async {
    state = state.copyWith(isLoading: true, clearError: true);
    try {
      final health = await ref.read(storageBackupGatewayProvider).getStorageHealth();
      if (!ref.mounted) return;
      state = health.copyWith(isLoading: false, textMessagesPreserved: true, clearError: true);
    } on UnimplementedError {
      if (!ref.mounted) return;
      state = state.copyWith(isLoading: false, clearError: true);
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(isLoading: false, errorMessage: resolveCoreErrorMessage(error));
    }
  }

  /// Evicts temporary cached media/thumbnails while preserving 100% of text messages in SQLite.
  Future<bool> quickClearMediaCache() async {
    if (state.isClearing) return false;
    state = state.copyWith(isClearing: true, clearError: true);
    try {
      final updated = await ref.read(storageBackupGatewayProvider).evictMediaCacheLru();
      if (!ref.mounted) return false;
      state = updated.copyWith(isClearing: false, textMessagesPreserved: true, clearError: true);
      return true;
    } on Object catch (error) {
      if (!ref.mounted) return false;
      state = state.copyWith(
        isClearing: false,
        textMessagesPreserved: true,
        errorMessage: resolveCoreErrorMessage(error),
      );
      return false;
    }
  }

  void applyStoragePressureEvent({
    required int freeBytes,
    required int reclaimableMediaBytes,
    int autoEvictedBytes = 0,
  }) {
    state = state.copyWith(
      freeBytes: freeBytes,
      reclaimableMediaBytes: reclaimableMediaBytes,
      autoEvictedBytes: autoEvictedBytes,
      textMessagesPreserved: true,
      clearError: true,
    );
  }
}
