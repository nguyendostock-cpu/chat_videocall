import 'dart:developer' as developer;
import 'dart:io';

import 'package:chat_client/shared/sdk/sdk_types.dart';

const String _appDataFolderName = 'chat_videocall';
const String _defaultDeviceName = 'chat-client';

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

/// Resolves OS-appropriate `db` and `media_cache` paths using pure `dart:io`, creating them
/// safely when [ensureDirectoriesExist] is enabled.
Future<AppStoragePaths> resolveAppStoragePaths({
  ClientPlatform? platformOverride,
  Map<String, String>? environmentOverride,
  String? tempDirPathOverride,
  String? localHostnameOverride,
  bool ensureDirectoriesExist = true,
}) async {
  final platform = platformOverride ?? detectClientPlatform();
  final env = environmentOverride ?? Platform.environment;
  final fallbackTemp = tempDirPathOverride ?? Directory.systemTemp.path;
  final separator = platform == ClientPlatform.windows ? r'\' : '/';
  final deviceName = resolveDeviceName(localHostnameOverride: localHostnameOverride);

  final primaryRoot = _resolveAppDataRoot(
    platform: platform,
    env: env,
    fallbackTemp: fallbackTemp,
    separator: separator,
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
    final fallbackRoot = _joinPath(fallbackTemp, _appDataFolderName, separator);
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

String _resolveAppDataRoot({
  required ClientPlatform platform,
  required Map<String, String> env,
  required String fallbackTemp,
  required String separator,
}) {
  final home = _nonEmpty(env['HOME']);
  return switch (platform) {
    ClientPlatform.windows => _joinPath(
        _nonEmpty(env['LOCALAPPDATA']) ?? _nonEmpty(env['APPDATA']) ?? fallbackTemp,
        _appDataFolderName,
        separator,
      ),
    ClientPlatform.macos => home != null
        ? _joinSegments(<String>[home, 'Library', 'Application Support', _appDataFolderName], '/')
        : _joinPath(fallbackTemp, _appDataFolderName, '/'),
    ClientPlatform.linux => _resolveLinuxRoot(env: env, home: home, fallbackTemp: fallbackTemp),
    ClientPlatform.ios => home != null
        ? _joinSegments(<String>[home, 'Library', 'Application Support', _appDataFolderName], '/')
        : _joinPath(fallbackTemp, _appDataFolderName, '/'),
    ClientPlatform.android => _joinPath(
        _nonEmpty(env['XDG_DATA_HOME']) ?? home ?? fallbackTemp,
        _appDataFolderName,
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
    return _joinPath(xdg, _appDataFolderName, '/');
  }
  if (home != null) {
    return _joinSegments(<String>[home, '.local', 'share', _appDataFolderName], '/');
  }
  return _joinPath(fallbackTemp, _appDataFolderName, '/');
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
