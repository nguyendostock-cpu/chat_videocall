import 'dart:async';

import 'package:chat_client/entities/call/screen_share_entities.dart';
import 'package:chat_client/entities/call/sfu_call_entities.dart';

/// Minimum supported viewport debounce duration (`200 ms`, `US-027`).
const int kMinViewportDebounceMs = 200;

/// Maximum supported viewport debounce duration (`300 ms`, `US-027`).
const int kMaxViewportDebounceMs = 300;

/// Output computed by [SfuViewportDebouncer] for pagination, pause/resume, and audio preservation.
class SfuViewportPlan {
  const SfuViewportPlan({
    required this.roomId,
    required this.profile,
    required this.currentPage,
    required this.totalPages,
    required this.visibleProducerIds,
    required this.pausedProducerIds,
    required this.preservedAudioConsumerIds,
    required this.isAppMinimized,
  });

  final String roomId;
  final SfuViewportProfile profile;
  final int currentPage;
  final int totalPages;
  final List<String> visibleProducerIds;
  final List<String> pausedProducerIds;
  final List<String> preservedAudioConsumerIds;
  final bool isAppMinimized;
}

/// Callback invoked once the `250 ms` debounce window settles.
typedef ViewportFlushCallback = FutureOr<void> Function(SfuViewportPlan plan);

/// Coalesces rapid page swipes, resize breakpoint switches, and minimize state transitions
/// with a `250 ms` debounce (`200..=300 ms`) while always preserving audio streams (`US-027`).
class SfuViewportDebouncer {
  SfuViewportDebouncer({
    required ViewportFlushCallback onFlush,
    int debounceMs = kViewportDebounceMs,
  })  : assert(
          debounceMs >= kMinViewportDebounceMs && debounceMs <= kMaxViewportDebounceMs,
          'Viewport debounce must stay within 200..=300 ms',
        ),
        _onFlush = onFlush,
        debounceDuration = Duration(milliseconds: debounceMs);

  final ViewportFlushCallback _onFlush;
  final Duration debounceDuration;
  Timer? _timer;
  SfuViewportPlan? _pendingPlan;
  SfuViewportPlan? _lastFlushedPlan;

  bool get hasPendingFlush => _timer != null && _timer!.isActive;
  SfuViewportPlan? get lastFlushedPlan => _lastFlushedPlan;

  /// Computes a synchronous viewport plan (for immediate UI pagination & off-page Pause badges).
  static SfuViewportPlan computePlan({
    required String roomId,
    required SfuViewportProfile profile,
    required int requestedPage,
    required List<SfuParticipantView> orderedParticipants,
    required bool isAppMinimized,
    ActiveScreenShareView? activeScreenShare,
  }) {
    final pageSize = profile.maxVisibleTiles;
    final totalPages =
        orderedParticipants.isEmpty ? 1 : (orderedParticipants.length + pageSize - 1) ~/ pageSize;
    final clampedPage = requestedPage.clamp(0, totalPages - 1);
    final start = clampedPage * pageSize;
    final end = (start + pageSize).clamp(start, orderedParticipants.length);

    final visibleIds = <String>[];
    final pausedIds = <String>[];
    final audioIds = <String>[];

    final shareProducerId = activeScreenShare?.producerId ?? activeScreenShare?.sourceId ?? '';
    if (activeScreenShare != null && !activeScreenShare.isLocal && shareProducerId.isNotEmpty) {
      if (isAppMinimized) {
        pausedIds.add(shareProducerId);
      } else {
        visibleIds.add(shareProducerId);
      }
    }

    for (var i = 0; i < orderedParticipants.length; i++) {
      final p = orderedParticipants[i];
      if (!p.isLocal && p.audioConsumerId != null && p.audioConsumerId!.isNotEmpty) {
        audioIds.add(p.audioConsumerId!);
      }
      final producerId = p.producerId;
      if (p.isLocal || producerId == null || producerId.isEmpty) {
        continue;
      }
      final onCurrentPage = i >= start && i < end;
      if (!isAppMinimized && onCurrentPage && !p.manualVideoPaused && !p.isAudioFirst) {
        visibleIds.add(producerId);
      } else {
        pausedIds.add(producerId);
      }
    }

    return SfuViewportPlan(
      roomId: roomId,
      profile: profile,
      currentPage: clampedPage,
      totalPages: totalPages,
      visibleProducerIds: visibleIds,
      pausedProducerIds: pausedIds,
      preservedAudioConsumerIds: audioIds,
      isAppMinimized: isAppMinimized,
    );
  }

  /// Schedules a debounced flush (`250 ms`), replacing any earlier pending burst in the window.
  SfuViewportPlan schedule({
    required String roomId,
    required SfuViewportProfile profile,
    required int requestedPage,
    required List<SfuParticipantView> orderedParticipants,
    required bool isAppMinimized,
    ActiveScreenShareView? activeScreenShare,
  }) {
    final plan = computePlan(
      roomId: roomId,
      profile: profile,
      requestedPage: requestedPage,
      orderedParticipants: orderedParticipants,
      isAppMinimized: isAppMinimized,
      activeScreenShare: activeScreenShare,
    );
    _pendingPlan = plan;
    _timer?.cancel();
    _timer = Timer(debounceDuration, _handleTimerFired);
    return plan;
  }

  /// Flushes the latest pending plan immediately (e.g., on teardown or explicit sync).
  Future<void> flushNow() async {
    _timer?.cancel();
    _timer = null;
    final pending = _pendingPlan;
    if (pending == null) return;
    _pendingPlan = null;
    _lastFlushedPlan = pending;
    await _onFlush(pending);
  }

  void cancel() {
    _timer?.cancel();
    _timer = null;
    _pendingPlan = null;
  }

  void dispose() {
    cancel();
  }

  void _handleTimerFired() {
    final pending = _pendingPlan;
    _pendingPlan = null;
    _timer = null;
    if (pending == null) return;
    _lastFlushedPlan = pending;
    unawaited(Future<void>.sync(() => _onFlush(pending)));
  }
}
