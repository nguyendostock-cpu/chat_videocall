import 'dart:async';

import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/entities/storage/storage_management_gateway.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Injectable probe for OS-native available disk bytes (`ADR-S3`).
typedef NativeAvailableDiskBytesProbe = Future<int?> Function({String? path});

/// Injectable resolver for OS media staging directory (`ADR-S2`).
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

/// Controller tracking 3-tier device storage pressure, read-only breakdown inspection,
/// and consent-gated cleanup (`US-031`, `S-Phase 1`).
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
    final dismissedUntil = state.dismissedInfoUntilMs;

    var mergedHealth = state;
    var hasBaseHealth = false;
    try {
      final health = await ref.read(storageBackupGatewayProvider).getStorageHealth();
      if (!ref.mounted) return;
      mergedHealth = health.copyWith(
        isLoading: false,
        textMessagesPreserved: true,
        clearError: true,
        dismissedInfoUntilMs: dismissedUntil,
      );
      hasBaseHealth = true;
      state = mergedHealth;
    } on UnimplementedError {
      if (!ref.mounted) return;
      mergedHealth = state.copyWith(isLoading: false, clearError: true);
      state = mergedHealth;
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(isLoading: false, errorMessage: resolveCoreErrorMessage(error));
      return;
    }

    final managementGateway = ref.read(storageManagementGatewayProvider);
    if (managementGateway is FallbackStorageManagementGateway) return;

    final hostAvailableBytes = await _probeNativeAvailableBytes();
    final stagingDirPath = await _resolveStagingDir();
    if (!ref.mounted) return;
    if (hostAvailableBytes != null) {
      final reported = await _reportHostBytesBestEffort(managementGateway, hostAvailableBytes);
      if (!ref.mounted) return;
      if (reported != null) {
        mergedHealth = reported.copyWith(
          isLoading: false,
          textMessagesPreserved: true,
          clearError: true,
          dismissedInfoUntilMs: dismissedUntil,
        );
      }
    }

    final breakdown = await _inspectBreakdownBestEffort(
      managementGateway,
      hostAvailableBytes: hostAvailableBytes,
      stagingDirPath: stagingDirPath,
    );
    if (!ref.mounted) return;
    if (breakdown == null) {
      if (hasBaseHealth) state = mergedHealth;
      return;
    }
    final reclaimable = breakdown.safeReclaimableBytes > 0
        ? breakdown.safeReclaimableBytes
        : mergedHealth.reclaimableMediaBytes;
    state = mergedHealth.copyWith(
      freeBytes: breakdown.availableBytes,
      reclaimableMediaBytes: reclaimable,
      alertLevel: breakdown.alertLevel,
      probeSource: breakdown.probeSource,
      breakdown: breakdown,
      isLoading: false,
      textMessagesPreserved: true,
      clearError: true,
      dismissedInfoUntilMs: dismissedUntil,
    );
  }

  /// Executes a user-confirmed [StorageCleanupPlan] while preserving 100% of text messages.
  Future<StorageCleanupResult?> executeCleanup(StorageCleanupPlan plan) async {
    if (state.isClearing || !plan.hasAnySelection) return null;
    if (plan.cleanLocalOnlyMediaOver14d && !plan.explicitPermanentLossAck) return null;
    state = state.copyWith(isClearing: true, clearError: true);
    try {
      final stagingDir = plan.stagingDirPath ?? await _resolveStagingDir();
      if (!ref.mounted) return null;
      final effectivePlan = stagingDir != null ? plan.copyWith(stagingDirPath: stagingDir) : plan;
      final result =
          await ref.read(storageManagementGatewayProvider).executeStorageCleanup(effectivePlan);
      if (!ref.mounted) return null;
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
      state = state.copyWith(
        isClearing: false,
        textMessagesPreserved: true,
        errorMessage: resolveCoreErrorMessage(error),
      );
      return null;
    }
  }

  /// Snoozes Tier-1 (`info`, `< 500 MB`) storage reminders for 24 hours.
  void dismissInfoAlertFor24Hours() {
    final nowMs = ref.read(storageClockMsProvider)();
    state = state.copyWith(dismissedInfoUntilMs: nowMs + kStorageInfoDismissDurationMs);
  }

  /// Evicts temporary cached media/thumbnails while preserving 100% of text messages in SQLite.
  Future<bool> quickClearMediaCache() async {
    if (state.isClearing) return false;
    state = state.copyWith(isClearing: true, clearError: true);
    try {
      final updated = await ref.read(storageBackupGatewayProvider).evictMediaCacheLru();
      if (!ref.mounted) return false;
      state = updated.copyWith(
        isClearing: false,
        textMessagesPreserved: true,
        clearError: true,
        dismissedInfoUntilMs: state.dismissedInfoUntilMs,
      );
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
      clearAlertLevel: true,
    );
  }

  Future<int?> _probeNativeAvailableBytes() async {
    try {
      return await ref.read(nativeAvailableDiskBytesProbeProvider)();
    } on Object {
      return null;
    }
  }

  Future<String?> _resolveStagingDir() async {
    try {
      return await ref.read(mediaStagingDirPathResolverProvider)();
    } on Object {
      return null;
    }
  }

  Future<StorageHealthState?> _reportHostBytesBestEffort(
    StorageManagementGateway gateway,
    int availableBytes,
  ) async {
    try {
      return await gateway.reportHostAvailableDiskBytes(availableBytes);
    } on UnimplementedError {
      // Legacy mocks and Phase 4 tests without StorageManagementGateway safely skip reporting.
      return null;
    } on Object {
      // Best-effort probe reporting must never block health refresh.
      return null;
    }
  }

  Future<StorageBreakdown?> _inspectBreakdownBestEffort(
    StorageManagementGateway gateway, {
    int? hostAvailableBytes,
    String? stagingDirPath,
  }) async {
    try {
      return await gateway.inspectStorageBreakdown(
        hostAvailableBytes: hostAvailableBytes,
        stagingDirPath: stagingDirPath,
      );
    } on UnimplementedError {
      return null;
    } on Object {
      return null;
    }
  }
}
