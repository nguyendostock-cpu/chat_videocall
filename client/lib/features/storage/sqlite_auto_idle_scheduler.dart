import 'dart:async';

import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Minimum cooldown between automatic idle SQLite maintenance runs (`>= 6h`).
const Duration kSqliteAutoIdleCooldown = Duration(hours: 6);

/// Delay after entering background/idle before running SQLite maintenance.
const Duration kSqliteAutoIdleDelay = Duration(seconds: 15);

/// Injectable wall clock for deterministic cooldown tests.
final sqliteAutoIdleClockProvider = Provider<DateTime Function()>((ref) => DateTime.now);

/// Injectable delay before running maintenance when backgrounded/idle.
final sqliteAutoIdleDelayProvider = Provider<Duration>((ref) => kSqliteAutoIdleDelay);

/// Injectable active-call predicate wired by `app/` so `features/storage` stays isolated.
final sqliteAutoIdleHasActiveCallProvider = Provider<bool>((ref) => false);

final sqliteAutoIdleSchedulerProvider =
    NotifierProvider.autoDispose<SqliteAutoIdleScheduler, SqliteAutoIdleState>(
  SqliteAutoIdleScheduler.new,
);

/// Immutable state tracking background/idle SQLite maintenance scheduling.
class SqliteAutoIdleState {
  const SqliteAutoIdleState({
    this.isRunning = false,
    this.hasPendingTimer = false,
    this.lastRunAt,
    this.lastReport,
  });

  final bool isRunning;
  final bool hasPendingTimer;
  final DateTime? lastRunAt;
  final MaintenanceReportDto? lastReport;

  SqliteAutoIdleState copyWith({
    bool? isRunning,
    bool? hasPendingTimer,
    DateTime? lastRunAt,
    MaintenanceReportDto? lastReport,
  }) {
    return SqliteAutoIdleState(
      isRunning: isRunning ?? this.isRunning,
      hasPendingTimer: hasPendingTimer ?? this.hasPendingTimer,
      lastRunAt: lastRunAt ?? this.lastRunAt,
      lastReport: lastReport ?? this.lastReport,
    );
  }
}

/// Schedules `runIdleMaintenance()` on background/idle with `>= 6h` cooldown, cancelling
/// immediately when a 1-1 or SFU call is active or on disposal (`0` pending timers).
class SqliteAutoIdleScheduler extends Notifier<SqliteAutoIdleState> {
  Timer? _idleTimer;
  bool _disposed = false;
  bool _externalActiveCall = false;
  AppLifecyclePhase _lastPhase = AppLifecyclePhase.foreground;

  @override
  SqliteAutoIdleState build() {
    _disposed = false;
    ref.onDispose(disposeTimers);
    ref.listen<bool>(sqliteAutoIdleHasActiveCallProvider, (_, hasCall) {
      if (hasCall) {
        cancelPendingTimer();
      }
    });
    return const SqliteAutoIdleState();
  }

  bool get _isCallActive => _externalActiveCall || ref.read(sqliteAutoIdleHasActiveCallProvider);

  /// Updates active call status from `app/` (1-1 P2P or SFU group call).
  void setActiveCall(bool active) {
    _externalActiveCall = active;
    if (active) {
      cancelPendingTimer();
    }
  }

  /// Responds to lifecycle changes; only schedules when backgrounded and authenticated.
  void onLifecycleChanged(AppLifecyclePhase phase, {bool isAuthenticated = true}) {
    _lastPhase = phase;
    if (phase != AppLifecyclePhase.background || !isAuthenticated) {
      cancelPendingTimer();
      return;
    }
    scheduleIfIdle();
  }

  /// Arms the idle maintenance timer if no call is active and cooldown (`>= 6h`) has elapsed.
  void scheduleIfIdle() {
    if (_disposed || state.isRunning || _isCallActive || !_cooldownElapsed()) {
      cancelPendingTimer();
      return;
    }
    cancelPendingTimer();
    final delay = ref.read(sqliteAutoIdleDelayProvider);
    state = state.copyWith(hasPendingTimer: true);
    _idleTimer = Timer(delay, () => unawaited(_executeMaintenance()));
  }

  /// Cancels any pending idle timer without running maintenance.
  void cancelPendingTimer() {
    _idleTimer?.cancel();
    _idleTimer = null;
    if (!_disposed && ref.mounted && state.hasPendingTimer) {
      state = state.copyWith(hasPendingTimer: false);
    }
  }

  /// Releases timer handles on provider disposal (`ref.onDispose`).
  void disposeTimers() {
    _disposed = true;
    _idleTimer?.cancel();
    _idleTimer = null;
  }

  Future<MaintenanceReportDto?> _executeMaintenance() async {
    _idleTimer = null;
    if (_disposed || !ref.mounted) return null;
    state = state.copyWith(hasPendingTimer: false);
    if (_lastPhase != AppLifecyclePhase.background ||
        state.isRunning ||
        _isCallActive ||
        !_cooldownElapsed()) {
      return null;
    }
    state = state.copyWith(isRunning: true);
    try {
      final report = await ref.read(chatCoreSdkProvider).runIdleMaintenance();
      if (_disposed || !ref.mounted) return null;
      state = state.copyWith(
        isRunning: false,
        lastRunAt: ref.read(sqliteAutoIdleClockProvider)(),
        lastReport: report,
      );
      return report;
    } on Object {
      if (!_disposed && ref.mounted) {
        state = state.copyWith(isRunning: false);
      }
      return null;
    }
  }

  bool _cooldownElapsed() {
    final last = state.lastRunAt;
    if (last == null) return true;
    final now = ref.read(sqliteAutoIdleClockProvider)();
    return now.difference(last) >= kSqliteAutoIdleCooldown;
  }
}
