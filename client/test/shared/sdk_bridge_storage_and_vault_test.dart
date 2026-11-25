import 'package:chat_client/shared/sdk/mobile_secret_token_vault.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../support/frb_sdk_fixtures.dart';

class _MockFlutterSecureStorage extends Mock implements FlutterSecureStorage {}

void main() {
  group('Platform storage paths & MobileSecretTokenVault', () {
    test('should resolve storage paths for all 5 platforms without external plugins', () async {
      // Arrange & Act
      final win = await resolveAppStoragePaths(
        platformOverride: ClientPlatform.windows,
        environmentOverride: const <String, String>{'LOCALAPPDATA': r'C:\Users\Dev\AppData\Local'},
        tempDirPathOverride: r'C:\Temp',
        localHostnameOverride: 'WIN-BOX',
        ensureDirectoriesExist: false,
      );
      final mac = await resolveAppStoragePaths(
        platformOverride: ClientPlatform.macos,
        environmentOverride: const <String, String>{'HOME': '/Users/dev'},
        tempDirPathOverride: '/tmp',
        localHostnameOverride: 'macbook.local',
        ensureDirectoriesExist: false,
      );
      final linuxXdg = await resolveAppStoragePaths(
        platformOverride: ClientPlatform.linux,
        environmentOverride: const <String, String>{
          'HOME': '/home/dev',
          'XDG_DATA_HOME': '/var/data',
        },
        tempDirPathOverride: '/tmp',
        localHostnameOverride: '   ',
        ensureDirectoriesExist: false,
      );
      final linuxHome = await resolveAppStoragePaths(
        platformOverride: ClientPlatform.linux,
        environmentOverride: const <String, String>{'HOME': '/home/dev'},
        tempDirPathOverride: '/tmp',
        localHostnameOverride: 'ubuntu-host',
        ensureDirectoriesExist: false,
      );
      final androidFallback = await resolveAppStoragePaths(
        platformOverride: ClientPlatform.android,
        environmentOverride: const <String, String>{},
        tempDirPathOverride: '/data/local/tmp',
        localHostnameOverride: 'pixel',
        ensureDirectoriesExist: false,
      );
      final ios = await resolveAppStoragePaths(
        platformOverride: ClientPlatform.ios,
        environmentOverride: const <String, String>{'HOME': '/var/mobile/Containers/App'},
        tempDirPathOverride: '/tmp',
        localHostnameOverride: 'iphone',
        ensureDirectoriesExist: false,
      );

      // Assert
      expect(win.dbDirPath, r'C:\Users\Dev\AppData\Local\chat_videocall\db');
      expect(win.mediaCacheDirPath, r'C:\Users\Dev\AppData\Local\chat_videocall\media_cache');
      expect(win.deviceName, 'WIN-BOX');
      expect(mac.dbDirPath, '/Users/dev/Library/Application Support/chat_videocall/db');
      expect(linuxXdg.dbDirPath, '/var/data/chat_videocall/db');
      expect(linuxXdg.deviceName, 'chat-client');
      expect(linuxHome.dbDirPath, '/home/dev/.local/share/chat_videocall/db');
      expect(androidFallback.dbDirPath, '/data/local/tmp/chat_videocall/db');
      expect(
        ios.dbDirPath,
        '/var/mobile/Containers/App/Library/Application Support/chat_videocall/db',
      );
      expect(isMobilePlatform(ClientPlatform.android), isTrue);
      expect(isMobilePlatform(ClientPlatform.ios), isTrue);
      expect(isMobilePlatform(ClientPlatform.linux), isFalse);
      expect(detectClientPlatform(operatingSystemOverride: 'windows'), ClientPlatform.windows);
      expect(detectClientPlatform(operatingSystemOverride: 'macos'), ClientPlatform.macos);
      expect(detectClientPlatform(operatingSystemOverride: 'android'), ClientPlatform.android);
      expect(detectClientPlatform(operatingSystemOverride: 'ios'), ClientPlatform.ios);
      expect(detectClientPlatform(operatingSystemOverride: 'fuchsia'), ClientPlatform.linux);
    });

    test('should read, write, and delete refresh tokens in MobileSecretTokenVault', () async {
      // Arrange
      final storage = InMemoryKeyValueSecretStorage();
      final vault = MobileSecretTokenVault(storage: storage);

      // Act & Assert
      expect(await vault.readRefreshToken(), isNull);
      await vault.saveRefreshToken('rt-initial-1');
      expect(await vault.readRefreshToken(), 'rt-initial-1');
      await vault.saveRefreshToken('rt-rotated-2');
      expect(await vault.readRefreshToken(), 'rt-rotated-2');
      await vault.saveRefreshToken(null);
      expect(await vault.readRefreshToken(), isNull);
      await vault.saveRefreshToken('rt-temp');
      await vault.deleteRefreshToken();
      expect(await vault.readRefreshToken(), isNull);
    });

    test('should self-heal corrupted Android Keystore entries on PlatformException (MED-W5-02)',
        () async {
      // Arrange
      final secureStorage = _MockFlutterSecureStorage();
      when(() => secureStorage.read(key: MobileSecretTokenVault.refreshTokenKey)).thenThrow(
        PlatformException(
          code: 'read_error',
          message: 'GeneralSecurityException: decryption failed',
        ),
      );
      when(() => secureStorage.delete(key: MobileSecretTokenVault.refreshTokenKey))
          .thenAnswer((_) async {});
      final adapter = FlutterKeyValueSecretStorage(storage: secureStorage);
      final vault = MobileSecretTokenVault(storage: adapter);

      // Act
      final token = await vault.readRefreshToken();

      // Assert
      expect(token, isNull);
      verify(() => secureStorage.delete(key: MobileSecretTokenVault.refreshTokenKey)).called(1);

      // Also resilient if delete itself throws PlatformException
      when(() => secureStorage.delete(key: MobileSecretTokenVault.refreshTokenKey)).thenThrow(
        PlatformException(code: 'delete_error', message: 'keystore unavailable'),
      );
      expect(await vault.readRefreshToken(), isNull);
    });
  });
}
