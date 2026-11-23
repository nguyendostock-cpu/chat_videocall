import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto.dart' as frb_dto;
import 'package:chat_client/src/rust/api/dto_auth.dart' as frb_auth;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../support/frb_sdk_fixtures.dart';

void main() {
  setUpAll(registerFrbFallbackValues);

  group('FrbChatCoreSdk lifecycle, auth, contacts & Riverpod override', () {
    late MockRustLibApi mockApi;
    late FrbChatCoreSdk sdk;

    setUp(() {
      mockApi = MockRustLibApi();
      sdk = FrbChatCoreSdk(api: mockApi);
    });

    test('should wire all lifecycle and maintenance methods through RustLibApi', () async {
      // Arrange
      when(() => mockApi.crateApiSystemInitCoreSdk(config: any(named: 'config')))
          .thenAnswer((_) async {});
      when(() => mockApi.crateApiSystemShutdownCoreSdk()).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiSystemSetMobileSecretTokens(
          refreshToken: any(named: 'refreshToken'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiSystemOnAppLifecycleChanged(state: any(named: 'state')),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiSystemOnNetworkChanged(status: any(named: 'status')),
      ).thenAnswer((_) async {});
      when(() => mockApi.crateApiSystemRunIdleMaintenance()).thenAnswer(
        (_) async => frb_dto.MaintenanceReportDto(
          reclaimedBytes: BigInt.from(8192),
          walCheckpointed: true,
        ),
      );
      when(
        () => mockApi.crateApiSystemExportDiagnosticLogs(destPath: any(named: 'destPath')),
      ).thenAnswer((_) async => '/tmp/diag.json');

      // Act
      await sdk.initCoreSdk(
        const CoreInitConfig(
          dbDirPath: '/tmp/db',
          mediaCacheDirPath: '/tmp/cache',
          serverBaseUrl: 'https://chat.example',
          wsUrl: 'wss://chat.example/v1/ws',
          platform: ClientPlatform.linux,
          appVersion: '0.1.0',
          deviceName: 'workstation',
        ),
      );
      await sdk.setMobileSecretTokens('rt-1');
      await sdk.onAppLifecycleChanged(AppLifecyclePhase.background);
      await sdk.onNetworkChanged(NetworkStatus.offline);
      final report = await sdk.runIdleMaintenance();
      final diagPath = await sdk.exportDiagnosticLogs('/tmp/diag.json');
      await sdk.shutdownCoreSdk();

      // Assert
      expect(report.reclaimedBytes, 8192);
      expect(report.walCheckpointed, isTrue);
      expect(diagPath, '/tmp/diag.json');
      verify(() => mockApi.crateApiSystemShutdownCoreSdk()).called(1);
    });

    test('should map all auth, password, device, profile, block & invite methods', () async {
      // Arrange
      const frbProfile = frb_auth.UserProfileDto(
        id: 'u-1',
        username: 'alice',
        displayName: 'Alice',
        email: 'alice@example.com',
        avatarMediaId: 'av-1',
      );
      const frbSession = frb_auth.AuthSessionDto(user: frbProfile, deviceId: 'dev-1');
      when(() => mockApi.crateApiAuthGetAuthConfig()).thenAnswer(
        (_) async => frb_auth.AuthConfigDto(
          allowPublicSignup: true,
          maxAttachmentBytes: BigInt.from(26214400),
          maxTextBytes: 16384,
        ),
      );
      when(() => mockApi.crateApiAuthAuthRegister(req: any(named: 'req')))
          .thenAnswer((_) async => frbSession);
      when(() => mockApi.crateApiAuthAuthLogin(req: any(named: 'req')))
          .thenAnswer((_) async => frbSession);
      when(() => mockApi.crateApiAuthAuthLogout()).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiAuthAuthChangePassword(
          currentPw: any(named: 'currentPw'),
          newPw: any(named: 'newPw'),
        ),
      ).thenAnswer((_) async {});
      when(() => mockApi.crateApiAuthAuthForgotPassword(email: any(named: 'email')))
          .thenAnswer((_) async {});
      when(
        () => mockApi.crateApiAuthAuthResetPassword(
          resetToken: any(named: 'resetToken'),
          newPw: any(named: 'newPw'),
        ),
      ).thenAnswer((_) async {});
      when(() => mockApi.crateApiAuthListDevices()).thenAnswer(
        (_) async => <frb_auth.DeviceDto>[
          const frb_auth.DeviceDto(
            deviceId: 'dev-1',
            deviceName: 'MacBook',
            platform: frb_dto.ClientPlatform.macos,
            appVersion: '0.1.0',
            lastSeenAtMs: 1700000000,
            isCurrent: true,
          ),
        ],
      );
      when(() => mockApi.crateApiAuthRevokeDevice(deviceId: any(named: 'deviceId')))
          .thenAnswer((_) async {});
      when(
        () => mockApi.crateApiAuthUpdatePushTokens(
          pushToken: any(named: 'pushToken'),
          voipPushToken: any(named: 'voipPushToken'),
        ),
      ).thenAnswer((_) async {});
      when(() => mockApi.crateApiContactsGetMyProfile()).thenAnswer((_) async => frbProfile);
      when(
        () => mockApi.crateApiContactsUpdateMyProfile(
          displayName: any(named: 'displayName'),
          avatarFilePath: any(named: 'avatarFilePath'),
        ),
      ).thenAnswer((_) async => frbProfile);
      when(
        () => mockApi.crateApiContactsSearchUsers(usernameQuery: any(named: 'usernameQuery')),
      ).thenAnswer((_) async => <frb_auth.UserProfileDto>[frbProfile]);
      when(() => mockApi.crateApiContactsListBlockedUsers()).thenAnswer(
        (_) async => <frb_auth.BlockedUserDto>[
          const frb_auth.BlockedUserDto(
            userId: 'u-bad',
            username: 'spammer',
            displayName: 'Spammer',
            blockedAtMs: 1700000050,
          ),
        ],
      );
      when(() => mockApi.crateApiContactsBlockUser(userId: any(named: 'userId')))
          .thenAnswer((_) async {});
      when(() => mockApi.crateApiContactsUnblockUser(userId: any(named: 'userId')))
          .thenAnswer((_) async {});
      when(() => mockApi.crateApiContactsCreateInvite(req: any(named: 'req'))).thenAnswer(
        (_) async => const frb_auth.InviteDto(
          code: 'INV-123',
          inviteType: frb_auth.InviteTypeDto.groupJoin,
          conversationId: 'conv-1',
          expiresAtMs: 1700099999,
        ),
      );
      when(() => mockApi.crateApiContactsRedeemInvite(code: any(named: 'code')))
          .thenAnswer((_) async => sampleFrbConversation());

      // Act
      final cfg = await sdk.getAuthConfig();
      final reg = await sdk.authRegister(
        username: 'alice',
        email: 'alice@example.com',
        password: 'password1234',
        displayName: 'Alice',
        inviteCode: 'INV-0',
      );
      final login = await sdk.authLogin(identifier: 'alice', password: 'password1234');
      await sdk.authChangePassword(currentPassword: 'old', newPassword: 'new');
      await sdk.authForgotPassword('alice@example.com');
      await sdk.authResetPassword(resetToken: 'tok', newPassword: 'new');
      final devices = await sdk.listDevices();
      await sdk.revokeDevice('dev-2');
      await sdk.updatePushTokens(pushToken: 'fcm-1', voipPushToken: 'voip-1');
      final me = await sdk.getMyProfile();
      final updatedMe = await sdk.updateMyProfile(
        displayName: 'Alice B',
        avatarFilePath: '/tmp/a.png',
      );
      final found = await sdk.searchUsers('ali');
      final blocked = await sdk.listBlockedUsers();
      await sdk.blockUser('u-bad');
      await sdk.unblockUser('u-bad');
      final invite = await sdk.createInvite(
        inviteType: InviteTypeDto.groupJoin,
        expiresInHours: 24,
        conversationId: 'conv-1',
        maxUses: 5,
      );
      final redeemed = await sdk.redeemInvite('INV-123');
      await sdk.authLogout();

      // Assert
      expect(cfg.allowPublicSignup, isTrue);
      expect(cfg.maxAttachmentBytes, 26214400);
      expect(reg.deviceId, 'dev-1');
      expect(login.user.username, 'alice');
      expect(devices.single.platform, ClientPlatform.macos);
      expect(me.id, 'u-1');
      expect(updatedMe.avatarMediaId, 'av-1');
      expect(found, hasLength(1));
      expect(blocked.single.userId, 'u-bad');
      expect(invite.inviteType, InviteTypeDto.groupJoin);
      expect(redeemed.serverHeadSeq, 42);
    });

    test('should work through RustLib.initMock and buildFrbChatCoreSdkOverride', () async {
      // Arrange
      frb_gen.RustLib.initMock(api: mockApi);
      addTearDown(frb_gen.RustLib.dispose);
      when(() => mockApi.crateApiAuthGetAuthConfig()).thenAnswer(
        (_) async => frb_auth.AuthConfigDto(
          allowPublicSignup: false,
          maxAttachmentBytes: BigInt.from(1024),
          maxTextBytes: 512,
        ),
      );
      final container = ProviderContainer(
        overrides: <Override>[buildFrbChatCoreSdkOverride()],
      );
      addTearDown(container.dispose);

      // Act
      final resolvedSdk = container.read(chatCoreSdkProvider);
      final cfg = await resolvedSdk.getAuthConfig();

      // Assert
      expect(resolvedSdk, isA<FrbChatCoreSdk>());
      expect(cfg.allowPublicSignup, isFalse);
      expect(cfg.maxTextBytes, 512);
    });

    test('should map authRestoreSession for both Some and None results', () async {
      // Arrange
      const restoredFrbSession = frb_auth.AuthSessionDto(
        user: frb_auth.UserProfileDto(
          id: 'u-offline',
          username: 'minh',
          displayName: 'Minh Local',
          avatarMediaId: 'av-9',
        ),
        deviceId: 'dev-local-1',
      );
      when(mockApi.crateApiAuthAuthRestoreSession).thenAnswer((_) async => restoredFrbSession);

      // Act
      final restored = await sdk.authRestoreSession();

      // Assert
      expect(restored, isNotNull);
      expect(restored!.user.id, 'u-offline');
      expect(restored.user.username, 'minh');
      expect(restored.user.displayName, 'Minh Local');
      expect(restored.user.avatarMediaId, 'av-9');
      expect(restored.deviceId, 'dev-local-1');

      // Arrange None case
      when(mockApi.crateApiAuthAuthRestoreSession).thenAnswer((_) async => null);

      // Act
      final empty = await sdk.authRestoreSession();

      // Assert
      expect(empty, isNull);
    });
  });
}
