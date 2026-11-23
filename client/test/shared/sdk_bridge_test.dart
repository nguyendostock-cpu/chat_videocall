import 'dart:async';

import 'package:chat_client/features/call/frb_sfu_call_gateway.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/mobile_secret_token_vault.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto.dart' as frb_dto;
import 'package:chat_client/src/rust/api/dto_auth.dart' as frb_auth;
import 'package:chat_client/src/rust/api/dto_calls.dart' as frb_calls;
import 'package:chat_client/src/rust/api/dto_chat.dart' as frb_chat;
import 'package:chat_client/src/rust/api/dto_events.dart' as frb_events;
import 'package:chat_client/src/rust/api/error.dart' as frb_err;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

class _MockRustLibApi extends Mock implements frb_gen.RustLibApi {}

class _InMemoryKeyValueSecretStorage implements KeyValueSecretStorage {
  final Map<String, String> _store = <String, String>{};

  @override
  Future<String?> read({required String key}) async => _store[key];

  @override
  Future<void> write({required String key, required String value}) async {
    _store[key] = value;
  }

  @override
  Future<void> delete({required String key}) async {
    _store.remove(key);
  }
}

frb_chat.ConversationSummaryDto _sampleFrbConv({String id = 'conv-1'}) {
  return frb_chat.ConversationSummaryDto(
    id: id,
    isGroup: true,
    title: 'Team VN',
    unreadCount: 3,
    lastMessageAtMs: 1700000100,
    avatarMediaId: 'm-avatar',
    myRole: frb_chat.MemberRoleDto.owner,
    lastMessagePreview: 'Xin chào',
    currentEpoch: 2,
    serverHeadSeq: BigInt.from(42),
    lastReadSeqId: BigInt.from(40),
  );
}

frb_chat.MessageDto _sampleFrbMessage({String id = 'srv-1'}) {
  return frb_chat.MessageDto(
    localRowid: 101,
    serverMsgId: id,
    clientMsgId: 'cli-1',
    conversationId: 'conv-1',
    senderId: 'u-1',
    msgType: frb_chat.MessageTypeDto.media,
    timelineEpoch: 2,
    seqId: BigInt.from(42),
    seqSubOrder: 0,
    bodyText: 'Ảnh đồng hồ',
    mediaId: 'med-1',
    media: frb_chat.MediaMetadataDto(
      mediaId: 'med-1',
      fileName: 'photo.jpg',
      mimeType: 'image/jpeg',
      sizeBytes: BigInt.from(4096),
      width: 800,
      height: 600,
      hasThumbnail: true,
    ),
    replyToMsgId: 'srv-0',
    sendStatus: 'SENT',
    createdAtMs: 1700000200,
    editedAtMs: 1700000250,
    systemEvent: frb_chat.ConversationEventDto(
      conversationId: 'conv-1',
      eventKind: 'ROLE_CHANGED',
      actorUserId: 'u-1',
      targetUserId: 'u-2',
      newRole: frb_chat.MemberRoleDto.admin,
      newTitle: 'Team VN',
      timelineEpoch: 2,
      seqId: BigInt.from(42),
    ),
    markerKind: frb_dto.TimelineMarkerKindDto.epochReset,
  );
}

void main() {
  setUpAll(() {
    registerFallbackValue(
      const frb_dto.CoreInitConfig(
        dbDirPath: '/tmp/db',
        mediaCacheDirPath: '/tmp/media',
        serverBaseUrl: 'https://chat.example',
        wsUrl: 'wss://chat.example/v1/ws',
        platform: frb_dto.ClientPlatform.windows,
        appVersion: '0.1.0',
        deviceName: 'pc',
      ),
    );
    registerFallbackValue(frb_dto.AppLifecyclePhase.foreground);
    registerFallbackValue(frb_dto.NetworkStatus.online);
    registerFallbackValue(
      const frb_auth.RegisterInput(
        username: 'u',
        email: 'e@x.y',
        password: 'pw',
        displayName: 'U',
      ),
    );
    registerFallbackValue(const frb_auth.LoginInput(identifier: 'u', password: 'pw'));
    registerFallbackValue(
      const frb_auth.CreateInviteInput(
        inviteType: frb_auth.InviteTypeDto.directContact,
        expiresInHours: 24,
      ),
    );
    registerFallbackValue(
      const frb_chat.CreateConversationInput(isGroup: false, memberUserIds: <String>[]),
    );
    registerFallbackValue(frb_chat.MemberRoleDto.member);
    registerFallbackValue(frb_chat.PageDirectionDto.before);
    registerFallbackValue(BigInt.zero);
    registerFallbackValue(frb_calls.CallMediaKindDto.audio);
    registerFallbackValue(
      const frb_calls.CallMediaStateDto(
        micMuted: false,
        cameraEnabled: false,
        screenShareActive: false,
        audioFirstFallbackActive: false,
      ),
    );
    registerFallbackValue(
      const frb_calls.IceCandidateDto(candidate: 'c', sdpMid: '0', sdpMlineIndex: 0),
    );
    registerFallbackValue(const frb_auth.AbuseReportInput(reasonCode: 'SPAM'));
  });

  group('FrbChatCoreSdk lifecycle, auth, contacts & Riverpod override', () {
    late _MockRustLibApi mockApi;
    late FrbChatCoreSdk sdk;

    setUp(() {
      mockApi = _MockRustLibApi();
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
          .thenAnswer((_) async => _sampleFrbConv());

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
      final storage = _InMemoryKeyValueSecretStorage();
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
  });

  group('FrbChatCoreSdk conversations, messages, FTS5 & media streaming', () {
    late _MockRustLibApi mockApi;
    late FrbChatCoreSdk sdk;

    setUp(() {
      mockApi = _MockRustLibApi();
      sdk = FrbChatCoreSdk(api: mockApi);
    });

    test('should map all conversation, RBAC, messaging, FTS5 & media methods', () async {
      // Arrange
      final conv = _sampleFrbConv();
      final detail = frb_chat.ConversationDetailDto(
        summary: conv,
        members: const <frb_chat.ConversationMemberDto>[
          frb_chat.ConversationMemberDto(
            userId: 'u-1',
            username: 'alice',
            displayName: 'Alice',
            role: frb_chat.MemberRoleDto.owner,
          ),
        ],
      );
      final msg = _sampleFrbMessage();

      when(
        () => mockApi.crateApiConversationsListConversations(
          limit: any(named: 'limit'),
          beforeMs: any(named: 'beforeMs'),
        ),
      ).thenAnswer((_) async => <frb_chat.ConversationSummaryDto>[conv]);
      when(() => mockApi.crateApiConversationsCreateConversation(req: any(named: 'req')))
          .thenAnswer((_) async => conv);
      when(
        () => mockApi.crateApiConversationsGetConversationDetails(convId: any(named: 'convId')),
      ).thenAnswer((_) async => detail);
      when(
        () => mockApi.crateApiConversationsUpdateConversation(
          convId: any(named: 'convId'),
          title: any(named: 'title'),
          avatarFilePath: any(named: 'avatarFilePath'),
        ),
      ).thenAnswer((_) async => conv);
      when(
        () => mockApi.crateApiConversationsAddConversationMembers(
          convId: any(named: 'convId'),
          userIds: any(named: 'userIds'),
        ),
      ).thenAnswer((_) async => detail);
      when(
        () => mockApi.crateApiConversationsUpdateMemberRole(
          convId: any(named: 'convId'),
          userId: any(named: 'userId'),
          role: any(named: 'role'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiConversationsRemoveMember(
          convId: any(named: 'convId'),
          userId: any(named: 'userId'),
          successorId: any(named: 'successorId'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiMessagesGetMessagesPage(
          convId: any(named: 'convId'),
          anchorRowid: any(named: 'anchorRowid'),
          direction: any(named: 'direction'),
          limit: any(named: 'limit'),
        ),
      ).thenAnswer((_) async => <frb_chat.MessageDto>[msg]);
      when(
        () => mockApi.crateApiMessagesSendTextMessage(
          convId: any(named: 'convId'),
          bodyText: any(named: 'bodyText'),
          replyToMsgId: any(named: 'replyToMsgId'),
        ),
      ).thenAnswer((_) async => msg);
      when(
        () => mockApi.crateApiMessagesRetryOutboxMessage(clientMsgId: any(named: 'clientMsgId')),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiMessagesEditMessage(
          convId: any(named: 'convId'),
          serverMsgId: any(named: 'serverMsgId'),
          newBody: any(named: 'newBody'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiMessagesRevokeMessage(
          convId: any(named: 'convId'),
          serverMsgId: any(named: 'serverMsgId'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiMessagesMarkConversationRead(
          convId: any(named: 'convId'),
          seqId: any(named: 'seqId'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiMessagesSearchMessagesFts(
          query: any(named: 'query'),
          convId: any(named: 'convId'),
          limit: any(named: 'limit'),
          offset: any(named: 'offset'),
        ),
      ).thenAnswer(
        (_) async => const <frb_chat.FtsSearchHitDto>[
          frb_chat.FtsSearchHitDto(
            localRowid: 101,
            conversationId: 'conv-1',
            snippet: '<b>đồng hồ</b>',
            createdAtMs: 1700000200,
            serverMsgId: 'srv-1',
            senderId: 'u-1',
          ),
        ],
      );
      when(
        () => mockApi.crateApiMediaSendMediaFile(
          convId: any(named: 'convId'),
          localFilePath: any(named: 'localFilePath'),
          caption: any(named: 'caption'),
        ),
      ).thenAnswer((_) async => msg);
      when(() => mockApi.crateApiMediaDownloadMediaFile(mediaId: any(named: 'mediaId')))
          .thenAnswer((_) async => '/tmp/cache/photo.jpg');
      when(
        () => mockApi.crateApiMediaEvictMediaCacheLru(
          targetFreeBytes: any(named: 'targetFreeBytes'),
        ),
      ).thenAnswer((_) async => BigInt.from(4096));

      // Act
      final convs = await sdk.listConversations(limit: 20, beforeMs: 1700000999);
      final created = await sdk.createConversation(
        isGroup: true,
        memberUserIds: const <String>['u-1', 'u-2'],
        title: 'Team VN',
      );
      final details = await sdk.getConversationDetails('conv-1');
      final updated = await sdk.updateConversation(
        conversationId: 'conv-1',
        title: 'Team VN 2',
        avatarFilePath: '/tmp/group.png',
      );
      final added = await sdk.addConversationMembers(
        conversationId: 'conv-1',
        userIds: const <String>['u-3'],
      );
      await sdk.updateMemberRole(
        conversationId: 'conv-1',
        userId: 'u-2',
        role: MemberRoleDto.admin,
      );
      await sdk.removeMember(
        conversationId: 'conv-1',
        userId: 'u-1',
        successorId: 'u-2',
      );
      final page = await sdk.getMessagesPage(
        conversationId: 'conv-1',
        direction: PageDirection.before,
        limit: 50,
        anchorRowId: 105,
      );
      final sent = await sdk.sendTextMessage(
        conversationId: 'conv-1',
        bodyText: 'Hello',
        replyToMsgId: 'srv-0',
      );
      await sdk.retryOutboxMessage('cli-1');
      await sdk.editMessage(
        conversationId: 'conv-1',
        serverMsgId: 'srv-1',
        newBody: 'Edited',
      );
      await sdk.revokeMessage(conversationId: 'conv-1', serverMsgId: 'srv-1');
      await sdk.markConversationRead(conversationId: 'conv-1', seqId: 42);
      final hits = await sdk.searchMessagesFts(
        query: 'dong ho',
        limit: 20,
        offset: 0,
        conversationId: 'conv-1',
      );
      final mediaMsg = await sdk.sendMediaFile(
        conversationId: 'conv-1',
        localFilePath: '/tmp/photo.jpg',
        caption: 'Ảnh',
      );
      final downloadedPath = await sdk.downloadMediaFile('med-1');
      final evicted = await sdk.evictMediaCacheLru(4096);

      // Assert
      expect(convs.single.title, 'Team VN');
      expect(created.myRole, MemberRoleDto.owner);
      expect(details.members.single.role, MemberRoleDto.owner);
      expect(updated.id, 'conv-1');
      expect(added.members, hasLength(1));
      expect(page.single.media?.fileName, 'photo.jpg');
      expect(page.single.systemEvent?.newRole, MemberRoleDto.admin);
      expect(page.single.markerKind, TimelineMarkerKind.epochReset);
      expect(sent.seqId, 42);
      expect(hits.single.snippet, '<b>đồng hồ</b>');
      expect(mediaMsg.msgType, MessageTypeDto.media);
      expect(downloadedPath, '/tmp/cache/photo.jpg');
      expect(evicted, 4096);
    });
  });

  group('FrbChatCoreSdk event stream & all 13 CoreEventKind mappings', () {
    test('should stream all 10 CoreEvent variants and invoke 3 side-channel callbacks', () async {
      // Arrange
      final mockApi = _MockRustLibApi();
      final controller = StreamController<frb_events.CoreEventEnvelope>();
      addTearDown(controller.close);
      when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => controller.stream);

      String? capturedToken;
      CallSignalNotification? capturedCall;
      SfuEventNotification? capturedSfu;
      final sdk = FrbChatCoreSdk(
        api: mockApi,
        onSecretStoreSaveRequested: (token) => capturedToken = token,
        onCallSignalReceived: (event) => capturedCall = event,
        onSfuEventReceived: (event) => capturedSfu = event,
      );

      final received = <CoreEvent>[];
      final sub = sdk.events.listen(received.add);
      addTearDown(sub.cancel);

      // Act: emit all 13 CoreEventKind envelopes
      final envelopes = <frb_events.CoreEventEnvelope>[
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.connectionStateChanged,
          state: frb_dto.ConnectionStateDto.connected,
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.forceLoggedOut,
          errorCode: frb_err.CoreErrorCode.sessionRevoked,
          userHintKey: L10nKeys.errorSessionRevoked,
        ),
        frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.conversationUpserted,
          conversation: _sampleFrbConv(),
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.conversationRemoved,
          conversationId: 'conv-1',
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.conversationMembersChanged,
          conversationId: 'conv-1',
        ),
        frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.messageUpserted,
          message: _sampleFrbMessage(),
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.messageRevoked,
          conversationId: 'conv-1',
          serverMsgId: 'srv-1',
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.timelineMarkerInserted,
          conversationId: 'conv-1',
          markerKind: frb_dto.TimelineMarkerKindDto.syncGapExpired,
        ),
        frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.readReceiptUpdated,
          conversationId: 'conv-1',
          userId: 'u-2',
          lastReadSeqId: BigInt.from(77),
        ),
        frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.mediaTransferProgress,
          mediaId: 'med-1',
          transferredBytes: BigInt.from(2048),
          totalBytes: BigInt.from(4096),
          transferState: frb_dto.MediaTransferStateDto.completed,
          localPath: '/tmp/med.jpg',
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.callSignalReceived,
          callEvent: frb_calls.CallSignalEventDto(
            callId: 'call-9',
            eventType: 'INVITE',
            payloadJson: '{"media":"VIDEO"}',
          ),
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.sfuEventReceived,
          roomId: 'room-3',
          sfuEventType: 'NEW_PRODUCER',
          sfuJsonPayload: '{"id":"p1"}',
        ),
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.secretStoreSaveRequested,
          refreshToken: 'rt-rotated',
        ),
      ];
      for (final env in envelopes) {
        controller.add(env);
      }
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(frb_events.CoreEventKind.values, hasLength(13));
      expect(received, hasLength(10));
      expect((received[0] as ConnectionStateChangedEvent).state, ConnectionStateDto.connected);
      expect((received[1] as ForceLoggedOutEvent).code, CoreErrorCode.sessionRevoked);
      expect((received[2] as ConversationUpsertedEvent).conversation.id, 'conv-1');
      expect((received[3] as ConversationRemovedEvent).conversationId, 'conv-1');
      expect((received[4] as ConversationMembersChangedEvent).conversationId, 'conv-1');
      expect((received[5] as MessageUpsertedEvent).message.serverMsgId, 'srv-1');
      expect((received[6] as MessageRevokedEvent).serverMsgId, 'srv-1');
      expect(
        (received[7] as TimelineMarkerInsertedEvent).kind,
        TimelineMarkerKind.syncGapExpired,
      );
      expect((received[8] as ReadReceiptUpdatedEvent).lastReadSeqId, 77);
      expect((received[9] as MediaTransferProgressEvent).localPath, '/tmp/med.jpg');
      expect(capturedCall?.callId, 'call-9');
      expect(capturedSfu?.roomId, 'room-3');
      expect(capturedToken, 'rt-rotated');
    });
  });

  group('FrbChatCoreSdk error translation (all 17 CoreErrorCode variants)', () {
    test('should translate all 17 FRB CoreErrorCode values 1:1 and wrap unknown errors', () async {
      // Arrange
      final mockApi = _MockRustLibApi();
      final sdk = FrbChatCoreSdk(api: mockApi);
      const expectedPairs = <(frb_err.CoreErrorCode, CoreErrorCode)>[
        (frb_err.CoreErrorCode.invalidInput, CoreErrorCode.invalidInput),
        (frb_err.CoreErrorCode.unauthenticated, CoreErrorCode.unauthenticated),
        (frb_err.CoreErrorCode.sessionRevoked, CoreErrorCode.sessionRevoked),
        (frb_err.CoreErrorCode.sessionCompromised, CoreErrorCode.sessionCompromised),
        (frb_err.CoreErrorCode.forbidden, CoreErrorCode.forbidden),
        (frb_err.CoreErrorCode.notFound, CoreErrorCode.notFound),
        (frb_err.CoreErrorCode.conflict, CoreErrorCode.conflict),
        (frb_err.CoreErrorCode.rateLimited, CoreErrorCode.rateLimited),
        (frb_err.CoreErrorCode.payloadTooLarge, CoreErrorCode.payloadTooLarge),
        (frb_err.CoreErrorCode.quotaExceeded, CoreErrorCode.quotaExceeded),
        (frb_err.CoreErrorCode.mediaExpired, CoreErrorCode.mediaExpired),
        (frb_err.CoreErrorCode.syncGapExpired, CoreErrorCode.syncGapExpired),
        (frb_err.CoreErrorCode.timelineEpochReset, CoreErrorCode.timelineEpochReset),
        (frb_err.CoreErrorCode.upgradeRequired, CoreErrorCode.upgradeRequired),
        (frb_err.CoreErrorCode.roomCapacityReached, CoreErrorCode.roomCapacityReached),
        (frb_err.CoreErrorCode.serviceUnavailable, CoreErrorCode.serviceUnavailable),
        (frb_err.CoreErrorCode.internal, CoreErrorCode.internal),
      ];

      // Act & Assert: verify every single one of the 17 error codes
      expect(frb_err.CoreErrorCode.values, hasLength(17));
      expect(expectedPairs, hasLength(17));
      for (final (frbCode, sdkCode) in expectedPairs) {
        when(mockApi.crateApiAuthGetAuthConfig).thenThrow(
          frb_err.CoreError(
            code: frbCode,
            isRetryable: frbCode == frb_err.CoreErrorCode.rateLimited,
            retryAfterMs: frbCode == frb_err.CoreErrorCode.rateLimited ? BigInt.from(3000) : null,
            userHintKey: L10nKeys.errorRateLimited,
          ),
        );

        await expectLater(
          sdk.getAuthConfig(),
          throwsA(
            isA<CoreError>()
                .having((e) => e.code, 'code', sdkCode)
                .having((e) => e.userHintKey, 'userHintKey', L10nKeys.errorRateLimited)
                .having(
                  (e) => e.retryAfterMs,
                  'retryAfterMs',
                  frbCode == frb_err.CoreErrorCode.rateLimited ? 3000 : null,
                ),
          ),
        );
      }

      // Act & Assert: unexpected raw exception maps safely to CoreErrorCode.internal
      when(mockApi.crateApiAuthGetAuthConfig).thenThrow(StateError('unexpected'));
      await expectLater(
        sdk.getAuthConfig(),
        throwsA(
          isA<CoreError>()
              .having((e) => e.code, 'code', CoreErrorCode.internal)
              .having((e) => e.userHintKey, 'userHintKey', L10nKeys.errorInternal),
        ),
      );

      // Direct mapper check preserves already-mapped CoreError instances
      const existing = CoreError(
        code: CoreErrorCode.mediaExpired,
        isRetryable: false,
        userHintKey: L10nKeys.errorMediaExpired,
      );
      expect(mapFrbError(existing), same(existing));
    });
  });

  group('FrbChatCoreSdk Phase 2 ChatCallSdk wiring (WP-19b)', () {
    test('should map all Phase 2 call signaling, safety APIs, watchCallEvents & provider',
        () async {
      // Arrange
      final mockApi = _MockRustLibApi();
      final eventsCtrl = StreamController<frb_events.CoreEventEnvelope>();
      addTearDown(eventsCtrl.close);
      when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => eventsCtrl.stream);
      when(mockApi.crateApiCallsGetIceServers).thenAnswer(
        (_) async => frb_calls.IceServersConfigDto(
          ttlSecs: BigInt.from(43200),
          iceServers: const <frb_calls.IceServerDto>[
            frb_calls.IceServerDto(
              urls: <String>['turns:turn.example:443?transport=tcp'],
              username: '1700000:u1',
              credential: 'cred',
            ),
          ],
        ),
      );
      when(
        () => mockApi.crateApiCallsCallStart1To1(
          convId: any(named: 'convId'),
          mediaKind: any(named: 'mediaKind'),
          sdpOffer: any(named: 'sdpOffer'),
        ),
      ).thenAnswer((_) async => 'call-42');
      when(
        () => mockApi.crateApiCallsCallAnswer(
          callId: any(named: 'callId'),
          sdpAnswer: any(named: 'sdpAnswer'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallReject(
          callId: any(named: 'callId'),
          reason: any(named: 'reason'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallHangup(
          callId: any(named: 'callId'),
          reason: any(named: 'reason'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallSendIceCandidate(
          callId: any(named: 'callId'),
          candidate: any(named: 'candidate'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallSendIceRestart(
          callId: any(named: 'callId'),
          sdp: any(named: 'sdp'),
          isAnswer: any(named: 'isAnswer'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallUpdateMediaState(
          callId: any(named: 'callId'),
          state: any(named: 'state'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsHandleIncomingCallPush(
          callId: any(named: 'callId'),
          conversationId: any(named: 'conversationId'),
          callerUserId: any(named: 'callerUserId'),
          callerDisplayName: any(named: 'callerDisplayName'),
          mediaKind: any(named: 'mediaKind'),
          createdAtMs: any(named: 'createdAtMs'),
          sdpOffer: any(named: 'sdpOffer'),
        ),
      ).thenAnswer((_) async {});
      when(() => mockApi.crateApiContactsReportAbuse(req: any(named: 'req')))
          .thenAnswer((_) async => 'rep-99');
      when(
        () => mockApi.crateApiAuthDeleteAccount(currentPassword: any(named: 'currentPassword')),
      ).thenAnswer((_) async {});

      final container = ProviderContainer(
        overrides: <Override>[buildFrbChatCoreSdkOverride(api: mockApi)],
      );
      addTearDown(container.dispose);

      // Act
      final coreSdk = container.read(chatCoreSdkProvider);
      final callSdk = container.read(chatCallSdkProvider);
      final callSignals = <CallSignalEventDto>[];
      final sub = callSdk.watchCallEvents().listen(callSignals.add);
      addTearDown(sub.cancel);

      final ice = await callSdk.getIceServers();
      final callId = await callSdk.callStart1to1(
        conversationId: 'conv-1',
        mediaKind: CallMediaKindDto.video,
        sdpOffer: 'v=0-offer',
      );
      await callSdk.callAnswer(callId: callId, sdpAnswer: 'v=0-ans');
      await callSdk.callSendIceCandidate(
        callId: callId,
        candidate: const IceCandidateDto(candidate: 'cand:1', sdpMid: '0', sdpMlineIndex: 0),
      );
      await callSdk.callSendIceRestart(callId: callId, sdp: 'v=0-restart', isAnswer: false);
      await callSdk.callUpdateMediaState(
        callId: callId,
        state: const CallMediaStateDto(
          micMuted: true,
          cameraEnabled: false,
          screenShareActive: false,
          audioFirstFallbackActive: true,
        ),
      );
      await callSdk.handleIncomingCallPush(
        callId: 'call-push-1',
        conversationId: 'conv-1',
        callerUserId: 'u-caller',
        callerDisplayName: 'Alice',
        mediaKind: CallMediaKindDto.audio,
        createdAtMs: 1700000500,
      );
      await callSdk.callReject(callId: 'call-push-1', reason: 'DECLINED');
      await callSdk.callHangup(callId: callId, reason: 'NORMAL');
      final reportId = await callSdk.reportAbuse(
        const AbuseReportInputDto(targetUserId: 'u-bad', reasonCode: 'SPAM'),
      );
      await callSdk.deleteAccount(currentPassword: 'pw-ok');

      eventsCtrl.add(
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.callSignalReceived,
          callEvent: frb_calls.CallSignalEventDto(
            callId: 'call-42',
            eventType: 'ANSWER',
            payloadJson: '{"sdp_answer":"v=0-ans"}',
          ),
        ),
      );
      await Future<void>.delayed(Duration.zero);

      // Assert
      expect(identical(coreSdk, callSdk), isTrue);
      expect(ice.ttlSecs, 43200);
      expect(ice.iceServers.single.urls.single, contains('turns:'));
      expect(callId, 'call-42');
      expect(reportId, 'rep-99');
      expect(callSignals.single.eventType, 'ANSWER');
      expect(callSignals.single.callId, 'call-42');
    });

    test('Phase 3 SFU FRB bridge and FrbSfuCallGateway map join, control, viewport, and events',
        () async {
      final mockApi = _MockRustLibApi();
      final eventsCtrl = StreamController<frb_events.CoreEventEnvelope>();
      addTearDown(eventsCtrl.close);
      when(mockApi.crateApiSystemSubscribeEvents).thenAnswer((_) => eventsCtrl.stream);
      when(
        () => mockApi.crateApiCallsCallJoinGroupSfu(
          conversationId: any(named: 'conversationId'),
          videoEnabled: any(named: 'videoEnabled'),
        ),
      ).thenAnswer(
        (_) async => frb_calls.SfuJoinInfoDto(
          callId: 'sfu-conv-g1',
          roomId: 'sfu-conv-g1',
          sfuEndpoint: 'wss://sfu.example',
          callJoinToken: 'jwt-group-1',
          expiresInSecs: BigInt.from(300),
          participantUserIds: const <String>['u-1', 'u-2', 'u-3'],
          canPublish: true,
          canScreenShare: true,
        ),
      );
      when(
        () => mockApi.crateApiCallsCallUpgradeToSfu(
          callId: any(named: 'callId'),
          inviteUserIds: any(named: 'inviteUserIds'),
        ),
      ).thenAnswer(
        (_) async => frb_calls.SfuJoinInfoDto(
          callId: 'call-1to1',
          roomId: 'sfu-mbb-1',
          sfuEndpoint: 'wss://sfu.mbb',
          callJoinToken: 'jwt-mbb-1',
          expiresInSecs: BigInt.from(300),
          participantUserIds: const <String>['u-1', 'u-2', 'u-3'],
          canPublish: true,
          canScreenShare: true,
        ),
      );
      when(
        () => mockApi.crateApiCallsSfuSendControl(
          roomId: any(named: 'roomId'),
          action: any(named: 'action'),
          jsonParams: any(named: 'jsonParams'),
        ),
      ).thenAnswer((_) async => '{"ok":true}');
      when(
        () => mockApi.crateApiCallsSfuUpdateViewport(
          roomId: any(named: 'roomId'),
          visibleProducerIds: any(named: 'visibleProducerIds'),
          isAppMinimized: any(named: 'isAppMinimized'),
        ),
      ).thenAnswer((_) async {});
      when(
        () => mockApi.crateApiCallsCallLeaveGroupSfu(roomId: any(named: 'roomId')),
      ).thenAnswer((_) async {});

      final container = ProviderContainer(
        overrides: <Override>[buildFrbChatCoreSdkOverride(api: mockApi)],
      );
      addTearDown(container.dispose);

      final callSdk = container.read(chatCallSdkProvider);
      final gateway = FrbSfuCallGateway(callSdk);
      final sfuEvents = <String>[];
      final sub =
          gateway.watchSfuEvents().listen((e) => sfuEvents.add('${e.eventType}:${e.peerUserId}'));
      addTearDown(sub.cancel);

      final joinInfo = await gateway.joinGroupCall(conversationId: 'conv-g1', videoEnabled: true);
      final mbbInfo =
          await gateway.callUpgradeToSfu(callId: 'call-1to1', inviteUserIds: const ['u-3']);
      final ctrlRes = await gateway.sfuSendControl(
        roomId: joinInfo.roomId,
        action: 'JOIN',
        params: const {'device_id': 'dev-1'},
      );
      await gateway.sfuUpdateViewport(
        roomId: joinInfo.roomId,
        visibleProducerIds: const ['v1', 'v2'],
        isAppMinimized: false,
      );
      await gateway.leaveGroupCall(roomId: joinInfo.roomId);

      eventsCtrl.add(
        const frb_events.CoreEventEnvelope(
          kind: frb_events.CoreEventKind.sfuEventReceived,
          roomId: 'sfu-conv-g1',
          sfuEventType: 'PEER_KICKED',
          sfuPeerUserId: 'u-3',
          sfuJsonPayload: '{}',
        ),
      );
      await Future<void>.delayed(Duration.zero);

      expect(joinInfo.roomId, 'sfu-conv-g1');
      expect(joinInfo.participantUserIds, hasLength(3));
      expect(mbbInfo.roomId, 'sfu-mbb-1');
      expect(ctrlRes, '{"ok":true}');
      expect(sfuEvents, const <String>['PEER_KICKED:u-3']);
    });
  });
}
