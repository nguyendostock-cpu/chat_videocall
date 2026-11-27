import 'dart:async';
import 'dart:developer' as developer;

import 'package:chat_client/app/app.dart';
import 'package:chat_client/app/phase4_gateways.dart';
import 'package:chat_client/app/phase4_storage_management_gateway.dart';
import 'package:chat_client/entities/e2ee/e2ee_gateway.dart';
import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/entities/storage/storage_management_gateway.dart';
import 'package:chat_client/entities/transport/telemetry_transport_gateway.dart';
import 'package:chat_client/features/storage/sqlite_auto_idle_scheduler.dart';
import 'package:chat_client/shared/sdk/mobile_secret_token_vault.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/sdk/sdk_storage_management_interface.dart';
import 'package:connectivity_plus/connectivity_plus.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;

const String defaultServerBaseUrl = String.fromEnvironment(
  'CHAT_SERVER_URL',
  defaultValue: 'https://127.0.0.1:8443',
);

const String defaultWsUrl = String.fromEnvironment(
  'CHAT_WS_URL',
  defaultValue: 'wss://127.0.0.1:8443/v1/ws',
);

const String defaultAppVersion = String.fromEnvironment('CHAT_APP_VERSION', defaultValue: '0.1.0');

/// Optional configuration and dependency overrides for [bootstrapWidget] and [bootstrapAndRunApp].
class BootstrapOptions {
  const BootstrapOptions({
    this.sdkOverride,
    this.sdkFactory,
    this.ensureFrbInit,
    this.secretVault,
    this.connectivityStream,
    this.platformOverride,
    this.storagePathsOverride,
    this.serverBaseUrl = defaultServerBaseUrl,
    this.wsUrl = defaultWsUrl,
    this.appVersion = defaultAppVersion,
    this.e2eeGatewayOverride,
    this.storageBackupGatewayOverride,
    this.storageManagementGatewayOverride,
    this.telemetryTransportGatewayOverride,
    this.mediaStagingDirResolver,
  });

  final ChatCoreSdk? sdkOverride;
  final BootstrapSdkFactory? sdkFactory;
  final Future<void> Function()? ensureFrbInit;
  final MobileSecretTokenVault? secretVault;
  final Stream<List<ConnectivityResult>>? connectivityStream;
  final ClientPlatform? platformOverride;
  final AppStoragePaths? storagePathsOverride;
  final String serverBaseUrl;
  final String wsUrl;
  final String appVersion;
  final E2eeGateway? e2eeGatewayOverride;
  final StorageBackupGateway? storageBackupGatewayOverride;
  final StorageManagementGateway? storageManagementGatewayOverride;
  final TelemetryTransportGateway? telemetryTransportGatewayOverride;
  final Future<String?> Function()? mediaStagingDirResolver;
}

/// Initializes FRB, `core-sdk`, mobile refresh token vault, and offline session, then returns
/// the root [ProviderScope] widget ready for [runApp] or widget tests (`BLK-G3-01`, `BLK-G3-02`).
Future<Widget> bootstrapWidget({BootstrapOptions options = const BootstrapOptions()}) async {
  final paths = options.storagePathsOverride ??
      await resolveAppStoragePaths(platformOverride: options.platformOverride);
  final isMobile = isMobilePlatform(paths.platform);
  if (paths.platform == ClientPlatform.ios || paths.platform == ClientPlatform.macos) {
    await excludeFromBackupBestEffort(<String>[paths.mediaCacheDirPath]);
  }

  if (options.sdkOverride == null && options.sdkFactory == null) {
    final initFrb = options.ensureFrbInit ?? ensureFrbInitialized;
    await initFrb();
  }

  final vault = isMobile ? (options.secretVault ?? MobileSecretTokenVault()) : null;
  final sdk = options.sdkOverride ??
      (options.sdkFactory ?? createBootstrapSdk)(
        onSecretStoreSaveRequested: vault == null
            ? null
            : (String? refreshToken) {
                unawaited(_persistMobileRefreshToken(vault, refreshToken));
              },
      );

  await sdk.initCoreSdk(
    CoreInitConfig(
      dbDirPath: paths.dbDirPath,
      mediaCacheDirPath: paths.mediaCacheDirPath,
      serverBaseUrl: options.serverBaseUrl,
      wsUrl: options.wsUrl,
      platform: paths.platform,
      appVersion: options.appVersion,
      deviceName: paths.deviceName,
    ),
  );

  if (vault != null) {
    final storedToken = await _readMobileRefreshToken(vault);
    await sdk.setMobileSecretTokens(storedToken);
  }

  final initialSession = await _restoreInitialSession(sdk);
  final phase4Sdk = switch (sdk) {
    final ChatPhase4Sdk p4 => p4,
    _ => null,
  };
  final storageManagementSdk = switch (sdk) {
    final ChatStorageManagementSdk sm => sm,
    _ => null,
  };
  final e2eeGateway = options.e2eeGatewayOverride ??
      (phase4Sdk != null ? FrbE2eeGateway(phase4Sdk) : const FallbackE2eeGateway());
  final storageGateway = options.storageBackupGatewayOverride ??
      (phase4Sdk != null
          ? FrbStorageBackupGateway(phase4Sdk)
          : const FallbackStorageBackupGateway());
  final storageManagementGateway = options.storageManagementGatewayOverride ??
      (storageManagementSdk != null
          ? FrbStorageManagementGateway(storageManagementSdk)
          : const FallbackStorageManagementGateway());
  final telemetryGateway = options.telemetryTransportGatewayOverride ??
      (phase4Sdk != null
          ? FrbTelemetryTransportGateway(phase4Sdk)
          : const FallbackTelemetryTransportGateway());

  if (storageManagementGateway is! FallbackStorageManagementGateway &&
      (options.storagePathsOverride == null || options.mediaStagingDirResolver != null)) {
    await _registerMediaStagingDirSafely(
      storageManagementGateway,
      stagingDirResolver: options.mediaStagingDirResolver,
    );
  }

  if (initialSession != null) {
    await _ingestIosNseSpoolSafely(e2eeGateway);
  }

  return ProviderScope(
    overrides: <Override>[
      chatCoreSdkProvider.overrideWithValue(sdk),
      initialAuthSessionProvider.overrideWithValue(initialSession),
      e2eeGatewayProvider.overrideWithValue(e2eeGateway),
      storageBackupGatewayProvider.overrideWithValue(storageGateway),
      storageManagementGatewayProvider.overrideWithValue(storageManagementGateway),
      telemetryTransportGatewayProvider.overrideWithValue(telemetryGateway),
      sqliteAutoIdleStorageDirProvider.overrideWithValue(paths.dbDirPath),
      connectivityStreamProvider.overrideWith(
        (ref) => options.connectivityStream ?? Connectivity().onConnectivityChanged,
      ),
    ],
    child: const ChatClientApp(),
  );
}

/// Production bootstrap entrypoint invoked by `client/lib/main.dart`.
Future<void> bootstrapAndRunApp({
  BootstrapOptions options = const BootstrapOptions(),
  void Function(Widget app) runAppFn = runApp,
}) async {
  WidgetsFlutterBinding.ensureInitialized();
  final app = await bootstrapWidget(options: options);
  runAppFn(app);
}

Future<String?> _readMobileRefreshToken(MobileSecretTokenVault vault) async {
  try {
    return await vault.readRefreshToken();
  } on Object catch (error, stackTrace) {
    developer.log(
      'Failed to read refresh token from mobile secure vault.',
      name: 'chat_client.bootstrap',
      error: error,
      stackTrace: stackTrace,
    );
    return null;
  }
}

Future<void> _persistMobileRefreshToken(MobileSecretTokenVault vault, String? refreshToken) async {
  try {
    await vault.saveRefreshToken(refreshToken);
  } on Object catch (error, stackTrace) {
    developer.log(
      'Failed to update refresh token in mobile secure vault.',
      name: 'chat_client.bootstrap',
      error: error,
      stackTrace: stackTrace,
    );
  }
}

Future<AuthSessionDto?> _restoreInitialSession(ChatCoreSdk sdk) async {
  try {
    return await sdk.authRestoreSession();
  } on Object catch (error, stackTrace) {
    developer.log(
      'Failed to restore offline session during bootstrap; falling back to login.',
      name: 'chat_client.bootstrap',
      error: error,
      stackTrace: stackTrace,
    );
    return null;
  }
}

Future<void> _ingestIosNseSpoolSafely(E2eeGateway e2eeGateway) async {
  try {
    await e2eeGateway.ingestIosNseSpool();
  } on Object catch (error, stackTrace) {
    developer.log(
      'Skipped iOS NSE encrypted spool ingestion during bootstrap.',
      name: 'chat_client.bootstrap',
      error: error,
      stackTrace: stackTrace,
    );
  }
}

Future<void> _registerMediaStagingDirSafely(
  StorageManagementGateway gateway, {
  Future<String?> Function()? stagingDirResolver,
}) async {
  final stagingDir = await resolveMediaStagingDirBestEffort(overrideResolver: stagingDirResolver);
  if (stagingDir == null) return;
  try {
    await gateway.inspectStorageBreakdown(stagingDirPath: stagingDir);
  } on Object catch (error, stackTrace) {
    developer.log(
      'Skipped initial media_staging registration during bootstrap.',
      name: 'chat_client.bootstrap',
      error: error,
      stackTrace: stackTrace,
    );
  }
}
