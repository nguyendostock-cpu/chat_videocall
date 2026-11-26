import 'dart:developer' as developer;
import 'dart:io';

import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

const String _appDataFolderName = 'chat_videocall';
const String _defaultDeviceName = 'chat-client';
const MethodChannel _platformStorageChannel = MethodChannel('chat.videocall/platform_storage');

/// Resolved OS-specific runtime directories and host identity for `core-sdk` initialization.
class AppStoragePaths {
  const AppStoragePaths({
    required this.platform,
    required this.deviceName,
    required this.dbDirPath,
    required this.mediaCacheDirPath,
  });

  final ClientPlatform platform;
  final String deviceName;
  final String dbDirPath;
  final String mediaCacheDirPath;
}

/// Detects the current [ClientPlatform] using `dart:io` without external plugins.
ClientPlatform detectClientPlatform({String? operatingSystemOverride}) {
  final os = (operatingSystemOverride ?? Platform.operatingSystem).toLowerCase();
  return switch (os) {
    'windows' => ClientPlatform.windows,
    'macos' => ClientPlatform.macos,
    'linux' => ClientPlatform.linux,
    'android' => ClientPlatform.android,
    'ios' => ClientPlatform.ios,
    _ => ClientPlatform.linux,
  };
}

/// Returns true when [platform] uses Flutter mobile Keychain/Keystore secret delegation.
bool isMobilePlatform(ClientPlatform platform) {
  return platform == ClientPlatform.android || platform == ClientPlatform.ios;
}

/// Resolves a non-empty device name from `Platform.localHostname`.
String resolveDeviceName({String? localHostnameOverride}) {
  final candidate = (localHostnameOverride ?? _safeLocalHostname()).trim();
  return candidate.isEmpty ? _defaultDeviceName : candidate;
}

/// Resolves OS-appropriate `db` and `media_cache` paths using pure `dart:io` and the Android
/// `chat.videocall/platform_storage` MethodChannel (`getAppFilesDir`), creating them safely when
/// [ensureDirectoriesExist] is enabled.
Future<AppStoragePaths> resolveAppStoragePaths({
  ClientPlatform? platformOverride,
  Map<String, String>? environmentOverride,
  String? tempDirPathOverride,
  String? localHostnameOverride,
  Future<String?> Function()? androidFilesDirResolver,
  bool ensureDirectoriesExist = true,
}) async {
  final platform = platformOverride ?? detectClientPlatform();
  final env = environmentOverride ?? Platform.environment;
  final fallbackTemp = tempDirPathOverride ?? Directory.systemTemp.path;
  final separator = platform == ClientPlatform.windows ? r'\' : '/';
  final deviceName = resolveDeviceName(localHostnameOverride: localHostnameOverride);

  String? androidFilesDir;
  if (platform == ClientPlatform.android) {
    androidFilesDir = await _resolveAndroidFilesDir(androidFilesDirResolver);
  }

  final primaryRoot = _resolveAppDataRoot(
    platform: platform,
    env: env,
    fallbackTemp: fallbackTemp,
    separator: separator,
    androidFilesDir: androidFilesDir,
  );
  final primaryPaths = _buildPaths(
    platform: platform,
    deviceName: deviceName,
    rootDir: primaryRoot,
    separator: separator,
  );

  if (!ensureDirectoriesExist) {
    return primaryPaths;
  }

  try {
    await _ensureDirs(primaryPaths);
    return primaryPaths;
  } on FileSystemException catch (error, stackTrace) {
    developer.log(
      'Primary app storage path unavailable; falling back to system temp directory.',
      name: 'chat_client.storage_paths',
      error: error,
      stackTrace: stackTrace,
    );
    final fallbackRoot = _appendAppDataFolderIdempotent(fallbackTemp, separator);
    final fallbackPaths = _buildPaths(
      platform: platform,
      deviceName: deviceName,
      rootDir: fallbackRoot,
      separator: separator,
    );
    await _ensureDirs(fallbackPaths);
    return fallbackPaths;
  }
}

String _safeLocalHostname() {
  try {
    return Platform.localHostname;
  } on Object {
    return _defaultDeviceName;
  }
}

Future<String?> _resolveAndroidFilesDir(Future<String?> Function()? overrideResolver) async {
  if (overrideResolver != null) {
    return overrideResolver();
  }
  try {
    final path = await _platformStorageChannel.invokeMethod<String>('getAppFilesDir');
    return _nonEmpty(path);
  } on MissingPluginException {
    return null;
  } on PlatformException catch (error, stackTrace) {
    developer.log(
      'Failed to query Android filesDir via platform_storage channel.',
      name: 'chat_client.storage_paths',
      error: error,
      stackTrace: stackTrace,
    );
    return null;
  } on FlutterError {
    // Pure Dart unit tests without WidgetsBinding initialized safely fall back to env/temp.
    return null;
  }
}

String _resolveAppDataRoot({
  required ClientPlatform platform,
  required Map<String, String> env,
  required String fallbackTemp,
  required String separator,
  String? androidFilesDir,
}) {
  final home = _nonEmpty(env['HOME']);
  return switch (platform) {
    ClientPlatform.windows => _appendAppDataFolderIdempotent(
        _nonEmpty(env['LOCALAPPDATA']) ?? _nonEmpty(env['APPDATA']) ?? fallbackTemp,
        separator,
      ),
    ClientPlatform.macos => home != null
        ? _joinSegments(<String>[home, 'Library', 'Application Support', _appDataFolderName], '/')
        : _appendAppDataFolderIdempotent(fallbackTemp, '/'),
    ClientPlatform.linux => _resolveLinuxRoot(env: env, home: home, fallbackTemp: fallbackTemp),
    ClientPlatform.ios => home != null
        ? _joinSegments(<String>[home, 'Library', 'Application Support', _appDataFolderName], '/')
        : _appendAppDataFolderIdempotent(fallbackTemp, '/'),
    ClientPlatform.android => _appendAppDataFolderIdempotent(
        _nonEmpty(androidFilesDir) ?? _nonEmpty(env['XDG_DATA_HOME']) ?? home ?? fallbackTemp,
        '/',
      ),
  };
}

String _resolveLinuxRoot({
  required Map<String, String> env,
  required String? home,
  required String fallbackTemp,
}) {
  final xdg = _nonEmpty(env['XDG_DATA_HOME']);
  if (xdg != null) {
    return _appendAppDataFolderIdempotent(xdg, '/');
  }
  if (home != null) {
    return _joinSegments(<String>[home, '.local', 'share', _appDataFolderName], '/');
  }
  return _appendAppDataFolderIdempotent(fallbackTemp, '/');
}

String _appendAppDataFolderIdempotent(String base, String separator) {
  var clean = base.trim();
  while (clean.length > 1 && (clean.endsWith('/') || clean.endsWith(r'\'))) {
    clean = clean.substring(0, clean.length - 1);
  }
  final lower = clean.toLowerCase();
  if (lower == _appDataFolderName ||
      lower.endsWith('/$_appDataFolderName') ||
      lower.endsWith(r'\' '$_appDataFolderName')) {
    return clean;
  }
  return _joinPath(clean, _appDataFolderName, separator);
}

AppStoragePaths _buildPaths({
  required ClientPlatform platform,
  required String deviceName,
  required String rootDir,
  required String separator,
}) {
  return AppStoragePaths(
    platform: platform,
    deviceName: deviceName,
    dbDirPath: _joinPath(rootDir, 'db', separator),
    mediaCacheDirPath: _joinPath(rootDir, 'media_cache', separator),
  );
}

Future<void> _ensureDirs(AppStoragePaths paths) async {
  await Directory(paths.dbDirPath).create(recursive: true);
  await Directory(paths.mediaCacheDirPath).create(recursive: true);
}

String? _nonEmpty(String? value) {
  final trimmed = value?.trim();
  if (trimmed == null || trimmed.isEmpty) {
    return null;
  }
  return trimmed;
}

String _joinPath(String base, String child, String separator) {
  final cleanBase =
      base.endsWith('/') || base.endsWith(r'\') ? base.substring(0, base.length - 1) : base;
  return '$cleanBase$separator$child';
}

String _joinSegments(List<String> segments, String separator) {
  var result = segments.first;
  for (var i = 1; i < segments.length; i++) {
    result = _joinPath(result, segments[i], separator);
  }
  return result;
}

Future<T?> _invokeStorageMethod<T>(String method, [Map<String, Object?>? args]) async {
  try {
    return await _platformStorageChannel.invokeMethod<T>(method, args);
  } on MissingPluginException {
    return null;
  } on PlatformException catch (error, stackTrace) {
    developer.log(
      'Platform storage channel call "$method" failed.',
      name: 'chat_client.storage_paths',
      error: error,
      stackTrace: stackTrace,
    );
    return null;
  } on FlutterError {
    return null;
  }
}

/// Queries OS-native available free disk bytes via `chat.videocall/platform_storage` (`ADR-S3`).
Future<int?> queryNativeAvailableDiskBytes({
  String? path,
  Future<int?> Function(String? path)? overrideResolver,
}) async {
  if (overrideResolver != null) return overrideResolver(path);
  final result = await _invokeStorageMethod<Object?>(
    'getAvailableDiskBytes',
    <String, Object?>{'path': path},
  );
  if (result is int) return result >= 0 ? result : null;
  if (result is num) {
    final bytes = result.toInt();
    return bytes >= 0 ? bytes : null;
  }
  return null;
}

/// Resolves the OS cache staging directory (`media_staging/`) via `platform_storage` (`ADR-S2`).
Future<String?> resolveMediaStagingDirPath({
  Future<String?> Function()? overrideResolver,
}) async {
  if (overrideResolver != null) return _nonEmpty(await overrideResolver());
  return _nonEmpty(await _invokeStorageMethod<String>('getMediaStagingDir'));
}

/// Best-effort wrapper around [resolveMediaStagingDirPath] that never throws (`HRK-W51B-03`).
Future<String?> resolveMediaStagingDirBestEffort({
  Future<String?> Function()? overrideResolver,
}) async {
  try {
    return await resolveMediaStagingDirPath(overrideResolver: overrideResolver);
  } on Object {
    return null;
  }
}

/// Marks cache/spool directories as excluded from iCloud/Time Machine backup (`STO-07`).
Future<bool> excludeFromBackupBestEffort(
  List<String> paths, {
  Future<bool> Function(List<String> paths)? overrideResolver,
}) async {
  final filtered = paths.map((p) => p.trim()).where((p) => p.isNotEmpty).toList();
  if (filtered.isEmpty) return false;
  if (overrideResolver != null) return overrideResolver(filtered);
  final ok = await _invokeStorageMethod<bool>(
    'excludeFromBackup',
    <String, Object?>{'paths': filtered},
  );
  return ok ?? false;
}
