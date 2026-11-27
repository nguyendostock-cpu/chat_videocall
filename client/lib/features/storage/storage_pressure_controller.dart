import 'dart:async';

import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/entities/storage/storage_management_gateway.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/media_cache_state.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

typedef NativeAvailableDiskBytesProbe = Future<int?> Function({String? path});
typedef MediaStagingDirPathResolver = Future<String?> Function();

final nativeAvailableDiskBytesProbeProvider = Provider<NativeAvailableDiskBytesProbe>(
  (ref) => queryNativeAvailableDiskBytes,
);
final mediaStagingDirPathResolverProvider = Provider<MediaStagingDirPathResolver>(
  (ref) => resolveMediaStagingDirBestEffort,
);
final storageClockMsProvider = Provider<int Function()>(
  (ref) => () => DateTime.now().millisecondsSinceEpoch,
);

typedef StoragePolicyUiState = ({StoragePolicy? policy, bool isSaving});

final storagePolicyStateProvider =
    NotifierProvider.autoDispose<_PolicyStateNotifier, StoragePolicyUiState>(
  _PolicyStateNotifier.new,
);

class _PolicyStateNotifier extends Notifier<StoragePolicyUiState> {
  @override
  StoragePolicyUiState build() => (policy: null, isSaving: false);
  void setPolicy(StoragePolicy? policy) => state = (policy: policy, isSaving: state.isSaving);
  void setSaving(bool isSaving) => state = (policy: state.policy, isSaving: isSaving);
}

/// Controller tracking 3-tier storage pressure, read-only breakdown inspection,
/// consent-gated cleanup, and soft quota / auto-clean policy (`US-031`, `S-Phase 1 & 2`).
final storagePressureControllerProvider =
    NotifierProvider<StoragePressureController, StorageHealthState>(StoragePressureController.new);

class StoragePressureController extends Notifier<StorageHealthState> {
  @override
  StorageHealthState build() {
    unawaited(Future<void>.microtask(refresh));
    return const StorageHealthState();
  }

  StorageHealthState _cleanHealth(StorageHealthState base, int? dismissedUntil) => base.copyWith(
        isLoading: false,
        textMessagesPreserved: true,
        clearError: true,
        dismissedInfoUntilMs: dismissedUntil,
      );

  Future<void> refresh() async {
    state = state.copyWith(isLoading: true, clearError: true);
    final dismissedUntil = state.dismissedInfoUntilMs;
    var merged = state;
    var hasBase = false;
    try {
      final health = await ref.read(storageBackupGatewayProvider).getStorageHealth();
      if (!ref.mounted) return;
      merged = _cleanHealth(health, dismissedUntil);
      hasBase = true;
      state = merged;
    } on UnimplementedError {
      if (!ref.mounted) return;
      merged = state.copyWith(isLoading: false, clearError: true);
      state = merged;
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(isLoading: false, errorMessage: resolveCoreErrorMessage(error));
      return;
    }

    final gateway = ref.read(storageManagementGatewayProvider);
    if (gateway is FallbackStorageManagementGateway) return;

    final hostBytes = await _safeRun<int?>(() => ref.read(nativeAvailableDiskBytesProbeProvider)());
    final stagingDir =
        await _safeRun<String?>(() => ref.read(mediaStagingDirPathResolverProvider)());
    if (!ref.mounted) return;
    if (hostBytes != null) {
      final reported = await _safeRun<StorageHealthState>(
        () => gateway.reportHostAvailableDiskBytes(hostBytes),
      );
      if (!ref.mounted) return;
      if (reported != null) merged = _cleanHealth(reported, dismissedUntil);
    }

    final bd = await _safeRun<StorageBreakdown>(
      () => gateway.inspectStorageBreakdown(
        hostAvailableBytes: hostBytes,
        stagingDirPath: stagingDir,
      ),
    );
    if (!ref.mounted) return;
    if (bd == null) {
      final policy = await _safeRun<StoragePolicy>(gateway.getStoragePolicy);
      if (ref.mounted && policy != null) {
        ref.read(storagePolicyStateProvider.notifier).setPolicy(policy);
      }
      if (hasBase && ref.mounted) state = merged;
      return;
    }
    ref.read(storagePolicyStateProvider.notifier).setPolicy(
          StoragePolicy(cleanupMode: bd.cleanupMode, mediaCacheQuotaBytes: bd.mediaCacheQuotaBytes),
        );
    final rec = bd.safeReclaimableBytes;
    state = _cleanHealth(merged, dismissedUntil).copyWith(
      freeBytes: bd.availableBytes,
      reclaimableMediaBytes: rec > 0 ? rec : merged.reclaimableMediaBytes,
      alertLevel: bd.alertLevel,
      probeSource: bd.probeSource,
      breakdown: bd,
    );
  }

  /// Executes a user-confirmed [StorageCleanupPlan] while preserving 100% of text messages.
  Future<StorageCleanupResult?> executeCleanup(StorageCleanupPlan plan) async {
    if (state.isClearing || !plan.hasAnySelection) return null;
    if (plan.cleanLocalOnlyMediaOver14d && !plan.explicitPermanentLossAck) return null;
    state = state.copyWith(isClearing: true, clearError: true);
    try {
      final stagingDir = plan.stagingDirPath ??
          await _safeRun<String?>(() => ref.read(mediaStagingDirPathResolverProvider)());
      if (!ref.mounted) return null;
      final effective = stagingDir != null ? plan.copyWith(stagingDirPath: stagingDir) : plan;
      final result =
          await ref.read(storageManagementGatewayProvider).executeStorageCleanup(effective);
      if (!ref.mounted) return null;
      if (plan.cleanRecoverableMediaUnder14d ||
          plan.cleanLocalOnlyMediaOver14d ||
          result.freedRecoverableMediaBytes > 0 ||
          result.freedLocalOnlyMediaBytes > 0 ||
          result.evictedEntries > 0) {
        ref.read(mediaCacheEpochProvider.notifier).bump();
      }
      state = state.copyWith(
        isClearing: false,
        lastFreedBytes: result.totalFreedBytes,
        textMessagesPreserved: result.textMessagesPreserved,
        clearError: true,
      );
      await refresh();
      if (ref.mounted) {
        state = state.copyWith(
          lastFreedBytes: result.totalFreedBytes,
          textMessagesPreserved: result.textMessagesPreserved,
        );
      }
      return result;
    } on Object catch (error) {
      if (!ref.mounted) return null;
      _setClearingError(error);
      return null;
    }
  }

  /// Compacts SQLite in place without touching messages or media files.
  Future<StorageCleanupResult?> optimizeSqliteInPlace() async {
    final gateway = ref.read(storageManagementGatewayProvider);
    if (gateway is! FallbackStorageManagementGateway) {
      return executeCleanup(
        const StorageCleanupPlan(cleanOrphansAndTemp: false, cleanRecoverableMediaUnder14d: false),
      );
    }
    if (state.isClearing) return null;
    state = state.copyWith(isClearing: true, clearError: true);
    try {
      final report = await ref.read(chatCoreSdkProvider).runIdleMaintenance();
      if (!ref.mounted) return null;
      final bytes = report.reclaimedBytes;
      state = state.copyWith(isClearing: false, lastFreedBytes: bytes, textMessagesPreserved: true);
      return StorageCleanupResult(
        freedOrphansBytes: 0,
        freedRecoverableMediaBytes: 0,
        freedLocalOnlyMediaBytes: 0,
        sqliteReclaimedBytes: bytes,
        totalFreedBytes: bytes,
        evictedEntries: 0,
      );
    } on Object catch (error) {
      if (!ref.mounted) return null;
      _setClearingError(error);
      return null;
    }
  }

  /// Persists soft media cache quota & opt-in auto-clean mode via [StorageManagementGateway].
  Future<StoragePolicy?> updateStoragePolicy(StoragePolicy policy) async {
    if (ref.read(storagePolicyStateProvider).isSaving) return null;
    ref.read(storagePolicyStateProvider.notifier).setSaving(true);
    state = state.copyWith(clearError: true);
    try {
      final updated = await ref.read(storageManagementGatewayProvider).setStoragePolicy(policy);
      if (!ref.mounted) return null;
      ref.read(storagePolicyStateProvider.notifier).setPolicy(updated);
      final current = state.breakdown;
      if (current != null) {
        state = state.copyWith(
          breakdown: current.copyWith(
            cleanupMode: updated.cleanupMode,
            mediaCacheQuotaBytes: updated.mediaCacheQuotaBytes,
          ),
        );
      }
      return updated;
    } on Object catch (error) {
      if (ref.mounted) state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
      return null;
    } finally {
      if (ref.mounted) ref.read(storagePolicyStateProvider.notifier).setSaving(false);
    }
  }

  /// Snoozes Tier-1 (`info`, `< 500 MB`) storage reminders for 24 hours.
  void dismissInfoAlertFor24Hours() => state = state.copyWith(
        dismissedInfoUntilMs: ref.read(storageClockMsProvider)() + kStorageInfoDismissDurationMs,
      );

  /// Evicts temporary cached media/thumbnails while preserving 100% of text messages in SQLite.
  Future<bool> quickClearMediaCache() async {
    if (state.isClearing) return false;
    state = state.copyWith(isClearing: true, clearError: true);
    try {
      final updated = await ref.read(storageBackupGatewayProvider).evictMediaCacheLru();
      if (!ref.mounted) return false;
      ref.read(mediaCacheEpochProvider.notifier).bump();
      state = _cleanHealth(updated, state.dismissedInfoUntilMs);
      return true;
    } on Object catch (error) {
      if (ref.mounted) _setClearingError(error);
      return false;
    }
  }

  void applyStoragePressureEvent({
    required int freeBytes,
    required int reclaimableMediaBytes,
    int autoEvictedBytes = 0,
  }) =>
      state = state.copyWith(
        freeBytes: freeBytes,
        reclaimableMediaBytes: reclaimableMediaBytes,
        autoEvictedBytes: autoEvictedBytes,
        textMessagesPreserved: true,
        clearError: true,
        clearAlertLevel: true,
      );

  void _setClearingError(Object error) => state = state.copyWith(
        isClearing: false,
        textMessagesPreserved: true,
        errorMessage: resolveCoreErrorMessage(error),
      );

  Future<T?> _safeRun<T>(Future<T> Function() fn) async {
    try {
      return await fn();
    } on Object {
      return null;
    }
  }
}
