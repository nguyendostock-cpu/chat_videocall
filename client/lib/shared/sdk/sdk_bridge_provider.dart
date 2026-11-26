import 'dart:async';
import 'dart:io';

import 'package:chat_client/shared/sdk/sdk_bridge_auth_mixin.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_calls_mixin.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_chat_mixin.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_events.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_phase4_mixin.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_storage_mixin.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/sdk/sdk_storage_management_interface.dart';
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart' show ExternalLibrary;

export 'package:chat_client/shared/sdk/sdk_bridge_events.dart'
    show CallSignalNotification, SfuEventNotification;

/// Production [ChatCoreSdk] & [ChatCallSdk] implementation backed by FRB v2 (`core-sdk`).
///
/// Accepts an optional [frb_gen.RustLibApi] so unit tests can inject a mock API directly without
/// loading the native dynamic library (or initialize via `RustLib.initMock(api: ...)`).
class FrbChatCoreSdk
    with
        FrbAuthAndContactsMixin,
        FrbChatOperationsMixin,
        FrbCallOperationsMixin,
        FrbPhase4OperationsMixin,
        FrbStorageManagementMixin
    implements ChatCoreSdk, ChatCallSdk, ChatPhase4Sdk, ChatStorageManagementSdk {
  FrbChatCoreSdk({
    frb_gen.RustLibApi? api,
    void Function(String? refreshToken)? onSecretStoreSaveRequested,
    void Function(CallSignalNotification event)? onCallSignalReceived,
    void Function(SfuEventNotification event)? onSfuEventReceived,
  })  : _injectedApi = api,
        _onSecretStoreSaveRequested = onSecretStoreSaveRequested,
        _onCallSignalReceived = onCallSignalReceived,
        _onSfuEventReceived = onSfuEventReceived;

  final frb_gen.RustLibApi? _injectedApi;
  final void Function(String? refreshToken)? _onSecretStoreSaveRequested;
  final void Function(CallSignalNotification event)? _onCallSignalReceived;
  final void Function(SfuEventNotification event)? _onSfuEventReceived;

  Stream<frb_events.CoreEventEnvelope>? _rawEventsBroadcast;
  Stream<CoreEvent>? _eventsBroadcast;

  @override
  frb_gen.RustLibApi get frbApi =>
      // Generated `RustLib.instance` is annotated `@internal` by FRB v2; exposed here for live FFI.
      // ignore: invalid_use_of_internal_member
      _injectedApi ?? frb_gen.RustLib.instance.api;

  @override
  Future<T> guardFrbCall<T>(Future<T> Function() action) async {
    try {
      return await action();
    } catch (error, stackTrace) {
      Error.throwWithStackTrace(mapFrbError(error), stackTrace);
    }
  }

  @override
  Stream<frb_events.CoreEventEnvelope> get rawFrbEvents {
    return _rawEventsBroadcast ??= frbApi.crateApiSystemSubscribeEvents().asBroadcastStream();
  }

  @override
  Stream<CoreEvent> get events {
    return _eventsBroadcast ??= rawFrbEvents
        .transform<CoreEvent>(
          StreamTransformer<frb_events.CoreEventEnvelope, CoreEvent>.fromHandlers(
            handleData: (envelope, sink) {
              final mapped = mapFrbEventEnvelope(
                envelope,
                onSecretStoreSaveRequested: _onSecretStoreSaveRequested,
                onCallSignalReceived: _onCallSignalReceived,
                onSfuEventReceived: _onSfuEventReceived,
              );
              if (mapped != null) {
                sink.add(mapped);
              }
            },
            handleError: (error, stackTrace, sink) {
              sink.addError(mapFrbError(error), stackTrace);
            },
          ),
        )
        .asBroadcastStream();
  }

  // Lifecycle & Maintenance

  @override
  Future<void> initCoreSdk(CoreInitConfig config) {
    return guardFrbCall(() => frbApi.crateApiSystemInitCoreSdk(config: toFrbInitConfig(config)));
  }

  /// Gracefully flushes `SQLite` WAL and stops `core-sdk` background tasks.
  Future<void> shutdownCoreSdk() {
    return guardFrbCall(frbApi.crateApiSystemShutdownCoreSdk);
  }

  @override
  Future<void> setMobileSecretTokens(String? refreshToken) {
    return guardFrbCall(
      () => frbApi.crateApiSystemSetMobileSecretTokens(refreshToken: refreshToken),
    );
  }

  @override
  Future<void> onAppLifecycleChanged(AppLifecyclePhase state) {
    return guardFrbCall(
      () => frbApi.crateApiSystemOnAppLifecycleChanged(state: toFrbLifecyclePhase(state)),
    );
  }

  @override
  Future<void> onNetworkChanged(NetworkStatus status) {
    return guardFrbCall(
      () => frbApi.crateApiSystemOnNetworkChanged(status: toFrbNetworkStatus(status)),
    );
  }

  @override
  Future<MaintenanceReportDto> runIdleMaintenance() {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiSystemRunIdleMaintenance();
      return fromFrbMaintenanceReport(raw);
    });
  }

  @override
  Future<String> exportDiagnosticLogs(String destPath) {
    return guardFrbCall(() => frbApi.crateApiSystemExportDiagnosticLogs(destPath: destPath));
  }
}

/// Factory signature used by `app/bootstrap.dart` to construct [FrbChatCoreSdk] without importing
/// generated `src/rust/**` bindings outside `shared/sdk/**`.
typedef BootstrapSdkFactory = FrbChatCoreSdk Function({
  void Function(String? refreshToken)? onSecretStoreSaveRequested,
  void Function(CallSignalNotification event)? onCallSignalReceived,
  void Function(SfuEventNotification event)? onSfuEventReceived,
});

/// Creates a [FrbChatCoreSdk] instance for app bootstrap or tests.
FrbChatCoreSdk createBootstrapSdk({
  frb_gen.RustLibApi? api,
  void Function(String? refreshToken)? onSecretStoreSaveRequested,
  void Function(CallSignalNotification event)? onCallSignalReceived,
  void Function(SfuEventNotification event)? onSfuEventReceived,
}) {
  return FrbChatCoreSdk(
    api: api,
    onSecretStoreSaveRequested: onSecretStoreSaveRequested,
    onCallSignalReceived: onCallSignalReceived,
    onSfuEventReceived: onSfuEventReceived,
  );
}

/// Wraps an optional [frb_gen.RustLibApi] into a [BootstrapSdkFactory] for FSD-compliant injection.
BootstrapSdkFactory createBootstrapSdkFactory({frb_gen.RustLibApi? api}) {
  return ({
    void Function(String? refreshToken)? onSecretStoreSaveRequested,
    void Function(CallSignalNotification event)? onCallSignalReceived,
    void Function(SfuEventNotification event)? onSfuEventReceived,
  }) {
    return createBootstrapSdk(
      api: api,
      onSecretStoreSaveRequested: onSecretStoreSaveRequested,
      onCallSignalReceived: onCallSignalReceived,
      onSfuEventReceived: onSfuEventReceived,
    );
  };
}

/// Initializes the native `flutter_rust_bridge` v2 dynamic library once at app startup.
///
/// Falls back cleanly for macOS app bundles (`Contents/Frameworks/libcore_sdk.dylib`) and iOS
/// statically linked `libcore_sdk.a` executables when default FRB search paths do not apply.
Future<void> ensureFrbInitialized() async {
  try {
    await frb_gen.RustLib.init();
  } on Object catch (error, stackTrace) {
    if (Platform.isMacOS) {
      final dylibPath =
          '${File(Platform.resolvedExecutable).parent.parent.path}/Frameworks/libcore_sdk.dylib';
      if (File(dylibPath).existsSync()) {
        await frb_gen.RustLib.init(externalLibrary: ExternalLibrary.open(dylibPath));
        return;
      }
    } else if (Platform.isIOS) {
      await frb_gen.RustLib.init(
        externalLibrary: ExternalLibrary.process(iKnowHowToUseIt: true),
      );
      return;
    }
    Error.throwWithStackTrace(error, stackTrace);
  }
}

/// Riverpod provider exposing the FRB v2-backed [FrbChatCoreSdk] instance.
final frbChatCoreSdkProvider = Provider<FrbChatCoreSdk>((ref) => FrbChatCoreSdk());

/// Builds the root [ProviderScope] override wiring [chatCoreSdkProvider] and
/// [chatCallSdkProvider] to [FrbChatCoreSdk].
Override buildFrbChatCoreSdkOverride({
  frb_gen.RustLibApi? api,
  void Function(String? refreshToken)? onSecretStoreSaveRequested,
  void Function(CallSignalNotification event)? onCallSignalReceived,
  void Function(SfuEventNotification event)? onSfuEventReceived,
}) {
  return chatCoreSdkProvider.overrideWithValue(
    createBootstrapSdk(
      api: api,
      onSecretStoreSaveRequested: onSecretStoreSaveRequested,
      onCallSignalReceived: onCallSignalReceived,
      onSfuEventReceived: onSfuEventReceived,
    ),
  );
}
