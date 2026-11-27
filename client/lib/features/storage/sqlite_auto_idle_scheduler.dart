import 'dart:async';
import 'dart:io';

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

/// Optional directory where `.chat_sqlite_auto_idle_ms` is persisted across process kills.
final sqliteAutoIdleStorageDirProvider = Provider<String?>((ref) => null);

/// Persists the last idle maintenance epoch timestamp (`>= 6h` cooldown across OS restarts).
abstract interface class SqliteAutoIdlePersistence {
  FutureOr<int?> readLastRunAtMs();
  FutureOr<void> writeLastRunAtMs(int epochMs);
}

/// File-backed persistence storing `.chat_sqlite_auto_idle_ms`; safe no-op when unconfigured.
class FileSqliteAutoIdlePersistence implements SqliteAutoIdlePersistence {
  const FileSqliteAutoIdlePersistence({this.directoryPath});

  final String? directoryPath;

  File? get _file {
    final dir = directoryPath?.trim();
    if (dir == null || dir.isEmpty) return null;
    final sep = dir.endsWith('/') || dir.endsWith(r'\') ? '' : Platform.pathSeparator;
    return File('$dir$sep.chat_sqlite_auto_idle_ms');
  }

  @override
  int? readLastRunAtMs() {
    try {
      final file = _file;
      if (file == null || !file.existsSync()) return null;
      final parsed = int.tryParse(file.readAsStringSync().trim());
      return parsed != null && parsed > 0 ? parsed : null;
    } on Object {
      return null;
    }
  }

  @override
  Future<void> writeLastRunAtMs(int epochMs) async {
    try {
      final file = _file;
      if (file == null) return;
      await file.parent.create(recursive: true);
      await file.writeAsString('$epochMs', flush: true);
    } on Object {
      // Best-effort persistence; never block or crash idle maintenance.
    }
  }
}

/// Persistence provider for [SqliteAutoIdleScheduler] cooldown timestamps.
final sqliteAutoIdlePersistenceProvider = Provider<SqliteAutoIdlePersistence>(
  (ref) =>
      FileSqliteAutoIdlePersistence(directoryPath: ref.watch(sqliteAutoIdleStorageDirProvider)),
);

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
  Future<void>? _hydrateFuture;
  bool _disposed = false;
  bool _externalActiveCall = false;
  AppLifecyclePhase _lastPhase = AppLifecyclePhase.foreground;

  @override
  SqliteAutoIdleState build() {
    _disposed = false;
    _hydrateFuture = null;
    ref.onDispose(disposeTimers);
    ref.listen<bool>(sqliteAutoIdleHasActiveCallProvider, (_, hasCall) {
      if (hasCall) {
        cancelPendingTimer();
      }
    });
    DateTime? initialLastRun;
    final raw = ref.read(sqliteAutoIdlePersistenceProvider).readLastRunAtMs();
    if (raw is int) {
      initialLastRun = DateTime.fromMillisecondsSinceEpoch(raw, isUtc: true);
    } else if (raw is Future<int?>) {
      _hydrateFuture = raw.then((ms) {
        if (!_disposed && ref.mounted && ms != null && state.lastRunAt == null) {
          state = state.copyWith(lastRunAt: DateTime.fromMillisecondsSinceEpoch(ms, isUtc: true));
          if (!_cooldownElapsed()) cancelPendingTimer();
        }
      });
    }
    return SqliteAutoIdleState(lastRunAt: initialLastRun);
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
    if (_hydrateFuture != null) {
      await _hydrateFuture;
      if (_disposed || !ref.mounted) return null;
    }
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
      final completedAt = ref.read(sqliteAutoIdleClockProvider)();
      await ref
          .read(sqliteAutoIdlePersistenceProvider)
          .writeLastRunAtMs(completedAt.millisecondsSinceEpoch);
      if (_disposed || !ref.mounted) return report;
      state = state.copyWith(
        isRunning: false,
        lastRunAt: completedAt,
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
