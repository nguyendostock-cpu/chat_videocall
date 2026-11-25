import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';

/// Injectable key-value secure storage contract for unit testing without native plugins.
abstract interface class KeyValueSecretStorage {
  Future<String?> read({required String key});
  Future<void> write({required String key, required String value});
  Future<void> delete({required String key});
}

/// Production [KeyValueSecretStorage] adapter backed by `flutter_secure_storage` (`Keychain`/`Keystore`).
class FlutterKeyValueSecretStorage implements KeyValueSecretStorage {
  FlutterKeyValueSecretStorage({FlutterSecureStorage? storage})
      : _storage = storage ??
            const FlutterSecureStorage(
              aOptions: AndroidOptions(resetOnError: true),
            );

  final FlutterSecureStorage _storage;

  @override
  Future<String?> read({required String key}) async {
    try {
      return await _storage.read(key: key);
    } on PlatformException {
      try {
        await _storage.delete(key: key);
      } on PlatformException {
        // Best-effort cleanup of corrupted Android Keystore entry.
      }
      return null;
    }
  }

  @override
  Future<void> write({required String key, required String value}) {
    return _storage.write(key: key, value: value);
  }

  @override
  Future<void> delete({required String key}) => _storage.delete(key: key);
}

/// Stores and clears the mobile refresh token delegated from `core-sdk` (`US-005` AC#1).
class MobileSecretTokenVault {
  MobileSecretTokenVault({KeyValueSecretStorage? storage})
      : _storage = storage ?? FlutterKeyValueSecretStorage();

  static const String refreshTokenKey = 'chat_client.refresh_token.v1';

  final KeyValueSecretStorage _storage;

  Future<String?> readRefreshToken() async {
    final token = await _storage.read(key: refreshTokenKey);
    if (token == null || token.isEmpty) {
      return null;
    }
    return token;
  }

  Future<void> saveRefreshToken(String? refreshToken) async {
    if (refreshToken == null || refreshToken.isEmpty) {
      await _storage.delete(key: refreshTokenKey);
      return;
    }
    await _storage.write(key: refreshTokenKey, value: refreshToken);
  }

  Future<void> deleteRefreshToken() => _storage.delete(key: refreshTokenKey);
}
