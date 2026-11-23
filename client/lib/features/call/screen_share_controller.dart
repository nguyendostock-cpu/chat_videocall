import 'dart:async';
import 'dart:io';

import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/platform/screen_share_bridge.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Optional test override to force Wayland Portal behavior in unit/widget tests.
final screenShareWaylandOverrideProvider = Provider<bool?>((ref) => null);

/// Reactive Riverpod controller orchestrating 5-OS Screen Sharing (`US-028`, `US-029`).
final screenShareControllerProvider = NotifierProvider<ScreenShareController, ScreenShareUiState>(
  ScreenShareController.new,
);

class ScreenShareController extends Notifier<ScreenShareUiState> {
  bool get _isWaylandSession {
    final override = ref.read(screenShareWaylandOverrideProvider);
    if (override != null) return override;
    if (ref.read(screenShareBridgeProvider).targetPlatform != TargetPlatform.linux) {
      return false;
    }
    try {
      final sessionType = Platform.environment['XDG_SESSION_TYPE']?.toLowerCase() ?? '';
      return sessionType == 'wayland' ||
          (Platform.environment['WAYLAND_DISPLAY']?.isNotEmpty ?? false);
    } on Object {
      return false;
    }
  }

  @override
  ScreenShareUiState build() {
    final eventSub = ref.watch(screenShareBridgeProvider).events.listen(
          (event) => unawaited(handleNativeEvent(event)),
        );
    ref.listen<GroupCallPhase>(
      groupCallControllerProvider.select((s) => s.phase),
      (prev, next) {
        if ((next == GroupCallPhase.ended || next == GroupCallPhase.kicked) && state.isSharing) {
          unawaited(stopSharing());
        }
      },
    );
    ref.onDispose(() {
      unawaited(eventSub.cancel());
    });
    return ScreenShareUiState.idle();
  }

  /// Runs OS-specific preflight / source discovery before starting `contentHint="detail"` sharing.
  Future<ScreenShareUiStatus> beginScreenShareFlow() async {
    final bridge = ref.read(screenShareBridgeProvider);
    final platform = bridge.targetPlatform;

    if (platform == TargetPlatform.macOS) {
      final preflight = await bridge.preflightPermission();
      if (!ref.mounted) return state.status;
      if (!preflight.granted) {
        state = state.copyWith(
          status: ScreenShareUiStatus.preflightBlockedMacos,
          requiresRestart: preflight.requiresRestart,
          clearNotice: true,
          clearError: true,
        );
        return ScreenShareUiStatus.preflightBlockedMacos;
      }
    }

    if (platform == TargetPlatform.android) {
      final granted = await bridge.requestPermission(
        callId: ref.read(groupCallControllerProvider).callId,
        roomId: ref.read(groupCallControllerProvider).roomId,
      );
      if (!ref.mounted) return state.status;
      if (!granted) {
        state = state.copyWith(
          status: ScreenShareUiStatus.idle,
          noticeKey: L10nKeys.screenShareAndroidDenied,
          clearError: true,
        );
        return ScreenShareUiStatus.idle;
      }
      await startCapture();
      return state.status;
    }

    if (platform == TargetPlatform.iOS) {
      await bridge.requestPermission(
        callId: ref.read(groupCallControllerProvider).callId,
        roomId: ref.read(groupCallControllerProvider).roomId,
      );
      if (!ref.mounted) return state.status;
      await startCapture();
      return state.status;
    }

    if (_isWaylandSession) {
      state = state.copyWith(
        status: ScreenShareUiStatus.awaitingOsPicker,
        clearNotice: true,
        clearError: true,
      );
      await startCapture();
      return state.status;
    }

    await refreshSources();
    return state.status;
  }

  /// Refreshes available displays and windows (Windows Per-Monitor DPI %, macOS, Linux X11).
  Future<void> refreshSources() async {
    state = state.copyWith(isLoadingSources: true, clearError: true);
    final raw = await ref.read(screenShareBridgeProvider).listSources();
    if (!ref.mounted) return;
    final mapped = <ScreenShareSourceInfo>[
      for (final s in raw)
        ScreenShareSourceInfo(
          sourceId: s.sourceId,
          title: s.title,
          isWindow: s.isWindow,
          width: s.width,
          height: s.height,
          dpiScalePercent: s.dpiScalePercent,
          isPrimary: s.isPrimary,
        ),
    ];
    state = state.copyWith(
      isLoadingSources: false,
      sources: mapped,
      selectedSourceId: mapped.isNotEmpty ? mapped.first.sourceId : null,
      clearSelectedSource: mapped.isEmpty,
    );
  }

  void selectSource(String sourceId) {
    state = state.copyWith(selectedSourceId: sourceId);
  }

  /// Starts native capture clamped to `contentHint="detail"`, `5..=15 fps`, `200..=800 kbps`.
  Future<bool> startCapture({
    String? sourceId,
    String? sourceTitle,
    int dpiScalePercent = 100,
    int targetFps = 12,
    int targetBitrateKbps = 450,
  }) async {
    final callState = ref.read(groupCallControllerProvider);
    final chosenId = sourceId ?? state.selectedSourceId;
    final matched = state.sources.where((s) => s.sourceId == chosenId).firstOrNull;
    final clampedFps = targetFps.clamp(5, 15);
    final clampedBitrate = targetBitrateKbps.clamp(200, 800);

    final result = await ref.read(screenShareBridgeProvider).startScreenShare(
          sourceId: chosenId,
          callId: callState.callId,
          roomId: callState.roomId,
          targetFps: clampedFps,
          targetBitrateKbps: clampedBitrate,
        );
    if (!ref.mounted) return false;
    if (result == null) {
      state = state.copyWith(status: ScreenShareUiStatus.idle);
      return false;
    }
    if (result.canceled) {
      state = state.copyWith(status: ScreenShareUiStatus.idle, clearError: true);
      return false;
    }
    if (result.errorCode == 'LINUX_PORTAL_UNAVAILABLE' || result.errorCode == 'PORTAL_MISSING') {
      state = state.copyWith(
        status: ScreenShareUiStatus.portalMissingLinux,
        missingPortalPackages: result.missingPackages,
        missingPortalCommand: result.installCommand,
      );
      return false;
    }
    if (result.errorCode == 'MACOS_TCC_DENIED') {
      state = state.copyWith(
        status: ScreenShareUiStatus.preflightBlockedMacos,
        requiresRestart: true,
      );
      return false;
    }
    if (result.awaitingPortal) {
      state = state.copyWith(status: ScreenShareUiStatus.awaitingOsPicker);
      return true;
    }
    final activeShare = ActiveScreenShareView(
      sharerUserId: ref.read(authSessionProvider)?.user.id ?? 'local-user',
      sharerDisplayName: ref.read(authSessionProvider)?.user.displayName ?? 'Bạn',
      sourceId: result.sourceId.isNotEmpty ? result.sourceId : (chosenId ?? 'screen-0'),
      sourceTitle: result.title ?? sourceTitle ?? matched?.title ?? 'Màn hình',
      dpiScalePercent: result.dpiScalePercent != 100
          ? result.dpiScalePercent
          : (matched?.dpiScalePercent ?? dpiScalePercent),
      textureId: result.textureId,
      isLocal: true,
      fps: result.fps,
      bitrateKbps: result.bitrateKbps,
    );
    state = state.copyWith(
      status: ScreenShareUiStatus.active,
      activeShare: activeShare,
      clearNotice: true,
      clearError: true,
    );
    await ref.read(groupCallControllerProvider.notifier).attachLocalScreenShare(activeShare);
    return true;
  }

  /// Stops local sharing cleanly while keeping the group call active.
  Future<void> stopSharing() async {
    final active = state.activeShare;
    await ref.read(screenShareBridgeProvider).stopScreenShare(
          sourceId: active?.sourceId,
          textureId: active?.textureId,
        );
    if (!ref.mounted) return;
    await ref.read(groupCallControllerProvider.notifier).clearLocalScreenShare();
    if (!ref.mounted) return;
    state = state.copyWith(
      status: ScreenShareUiStatus.idle,
      clearActiveShare: true,
      clearNotice: true,
    );
  }

  Future<bool> openSystemSettings() {
    return ref.read(screenShareBridgeProvider).openSystemSettings();
  }

  Future<bool> restartApp() {
    return ref.read(screenShareBridgeProvider).restartApp();
  }

  void dismissNotice() => state = state.copyWith(clearNotice: true, clearError: true);

  void resetDialogStatus() {
    if (state.status == ScreenShareUiStatus.preflightBlockedMacos ||
        state.status == ScreenShareUiStatus.portalMissingLinux) {
      state = state.copyWith(status: ScreenShareUiStatus.idle);
    }
  }

  /// Processes native events (`screen_share_stopped` / `portal_canceled` / `portal_missing`).
  Future<void> handleNativeEvent(ScreenShareNativeEvent event) async {
    switch (event.kind) {
      case ScreenShareNativeEventKind.started:
        final activeShare = ActiveScreenShareView(
          sharerUserId: ref.read(authSessionProvider)?.user.id ?? 'local-user',
          sharerDisplayName: ref.read(authSessionProvider)?.user.displayName ?? 'Bạn',
          sourceId: event.sourceId ?? 'screen-portal',
          sourceTitle: event.title ?? 'Wayland Screen',
          dpiScalePercent: event.dpiScalePercent,
          textureId: event.textureId,
          isLocal: true,
        );
        state = state.copyWith(
          status: ScreenShareUiStatus.active,
          activeShare: activeShare,
          clearNotice: true,
        );
        await ref.read(groupCallControllerProvider.notifier).attachLocalScreenShare(activeShare);
      case ScreenShareNativeEventKind.stopped:
        final notice =
            event.reason == 'source_closed' ? L10nKeys.screenShareWindowClosedNotice : null;
        await ref.read(screenShareBridgeProvider).stopScreenShare(
              sourceId: event.sourceId ?? state.activeShare?.sourceId,
              textureId: event.textureId ?? state.activeShare?.textureId,
            );
        if (!ref.mounted) return;
        await ref
            .read(groupCallControllerProvider.notifier)
            .clearLocalScreenShare(noticeKey: notice);
        if (!ref.mounted) return;
        state = state.copyWith(
          status: ScreenShareUiStatus.idle,
          clearActiveShare: true,
          noticeKey: notice,
          clearNotice: notice == null,
        );
      case ScreenShareNativeEventKind.portalCanceled:
        state = state.copyWith(
          status: ScreenShareUiStatus.idle,
          clearActiveShare: true,
          clearError: true,
        );
      case ScreenShareNativeEventKind.portalMissing:
        state = state.copyWith(
          status: ScreenShareUiStatus.portalMissingLinux,
          missingPortalPackages: event.missingPackages,
          missingPortalCommand: event.installCommand,
          clearActiveShare: true,
        );
    }
  }
}
