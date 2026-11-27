import 'dart:async';
import 'dart:developer' as developer;

import 'package:chat_client/entities/call/call_notification_prefs.dart';
import 'package:chat_client/entities/e2ee/e2ee_gateway.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/entities/transport/telemetry_transport_gateway.dart';
import 'package:chat_client/features/call/call_controller.dart';
import 'package:chat_client/features/call/group_call_controller.dart';
import 'package:chat_client/features/storage/sqlite_auto_idle_scheduler.dart';
import 'package:chat_client/features/storage/storage_pressure_controller.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Maps `connectivity_plus` results into [NetworkStatus] (`offline` when empty or all `none`).
NetworkStatus mapConnectivityToNetworkStatus(List<ConnectivityResult> results) {
  final hasConnection = results.any((result) => result != ConnectivityResult.none);
  return hasConnection ? NetworkStatus.online : NetworkStatus.offline;
}

/// Maps Flutter [AppLifecycleState] into [AppLifecyclePhase], returning `null` for `inactive`.
AppLifecyclePhase? mapAppLifecycleState(AppLifecycleState state) {
  return switch (state) {
    AppLifecycleState.resumed => AppLifecyclePhase.foreground,
    AppLifecycleState.paused || AppLifecycleState.hidden => AppLifecyclePhase.background,
    AppLifecycleState.detached => AppLifecyclePhase.detached,
    AppLifecycleState.inactive => null,
  };
}

/// Observes host OS lifecycle & connectivity transitions and forwards them to `core-sdk` (`US-024`).
class AppLifecycleObserver extends ConsumerStatefulWidget {
  const AppLifecycleObserver({required this.child, super.key});

  final Widget child;

  @override
  ConsumerState<AppLifecycleObserver> createState() => _AppLifecycleObserverState();
}

class _AppLifecycleObserverState extends ConsumerState<AppLifecycleObserver>
    with WidgetsBindingObserver {
  AppLifecyclePhase? _lastLifecyclePhase;
  NetworkStatus? _lastNetworkStatus;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  void _syncCallActivityToScheduler() {
    if (!mounted) return;
    final hasCall = ref.read(callControllerProvider).isActiveSession ||
        ref.read(groupCallControllerProvider).isLiveSession;
    ref.read(sqliteAutoIdleSchedulerProvider.notifier).setActiveCall(hasCall);
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final phase = mapAppLifecycleState(state);
    if (phase == null || phase == _lastLifecyclePhase) return;
    _lastLifecyclePhase = phase;
    ref.read(appIsForegroundProvider.notifier).setForeground(phase == AppLifecyclePhase.foreground);
    _syncCallActivityToScheduler();
    ref.read(sqliteAutoIdleSchedulerProvider.notifier).onLifecycleChanged(
          phase,
          isAuthenticated: ref.read(authSessionProvider) != null,
        );
    unawaited(_dispatchLifecycleChange(phase));
  }

  @override
  Widget build(BuildContext context) {
    ref.watch(sqliteAutoIdleSchedulerProvider.select((s) => s.hasPendingTimer));
    ref.listen<bool>(
      callControllerProvider.select((s) => s.isActiveSession),
      (_, __) => _syncCallActivityToScheduler(),
    );
    ref.listen<bool>(
      groupCallControllerProvider.select((s) => s.isLiveSession),
      (_, __) => _syncCallActivityToScheduler(),
    );
    ref.listen<AsyncValue<List<ConnectivityResult>>>(connectivityStreamProvider, (_, next) {
      if (next case AsyncData<List<ConnectivityResult>>(value: final results)) {
        final status = mapConnectivityToNetworkStatus(results);
        if (status == _lastNetworkStatus) return;
        _lastNetworkStatus = status;
        unawaited(_dispatchNetworkChange(status));
      }
    });
    return widget.child;
  }

  Future<void> _dispatchLifecycleChange(AppLifecyclePhase phase) async {
    final sdk = ref.read(chatCoreSdkProvider);
    try {
      await sdk.onAppLifecycleChanged(phase);
    } on Object catch (error, stackTrace) {
      developer.log(
        'Failed to forward lifecycle transition to core-sdk.',
        name: 'chat_client.lifecycle',
        error: error,
        stackTrace: stackTrace,
      );
    }
    if (phase == AppLifecyclePhase.foreground) {
      await _onForegroundPhase4Sync();
    }
    if (phase == AppLifecyclePhase.foreground || phase == AppLifecyclePhase.background) {
      await _flushTelemetryIfOptedIn();
    }
    if (phase == AppLifecyclePhase.detached && sdk is FrbChatCoreSdk) {
      try {
        await sdk.shutdownCoreSdk();
      } on Object catch (error, stackTrace) {
        developer.log(
          'Failed to shutdown core-sdk on detached transition.',
          name: 'chat_client.lifecycle',
          error: error,
          stackTrace: stackTrace,
        );
      }
    }
  }

  Future<void> _onForegroundPhase4Sync() async {
    if (!mounted || ref.read(authSessionProvider) == null) return;
    try {
      await ref.read(e2eeGatewayProvider).ingestIosNseSpool();
    } on Object catch (error, stackTrace) {
      developer.log(
        'Skipped iOS NSE encrypted spool ingestion on foreground resume.',
        name: 'chat_client.lifecycle',
        error: error,
        stackTrace: stackTrace,
      );
    }
    if (!mounted) return;
    try {
      await ref.read(storagePressureControllerProvider.notifier).refresh();
    } on Object catch (error, stackTrace) {
      developer.log(
        'Failed to refresh storage pressure health on foreground resume.',
        name: 'chat_client.lifecycle',
        error: error,
        stackTrace: stackTrace,
      );
    }
  }

  Future<void> _flushTelemetryIfOptedIn() async {
    if (!mounted || ref.read(authSessionProvider) == null) return;
    try {
      await ref.read(telemetryTransportGatewayProvider).flushTelemetryIfOptedIn();
    } on Object catch (error, stackTrace) {
      developer.log(
        'Skipped opt-in telemetry flush on lifecycle transition.',
        name: 'chat_client.lifecycle',
        error: error,
        stackTrace: stackTrace,
      );
    }
  }

  Future<void> _dispatchNetworkChange(NetworkStatus status) async {
    final sdk = ref.read(chatCoreSdkProvider);
    try {
      await sdk.onNetworkChanged(status);
    } on Object catch (error, stackTrace) {
      developer.log(
        'Failed to forward network status transition to core-sdk.',
        name: 'chat_client.lifecycle',
        error: error,
        stackTrace: stackTrace,
      );
    }
  }
}
