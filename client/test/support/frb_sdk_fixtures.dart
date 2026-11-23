import 'package:chat_client/shared/sdk/mobile_secret_token_vault.dart';
import 'package:chat_client/shared/sdk/platform_storage_paths.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/src/rust/api/dto.dart' as frb_dto;
import 'package:chat_client/src/rust/api/dto_auth.dart' as frb_auth;
import 'package:chat_client/src/rust/api/dto_calls.dart' as frb_calls;
import 'package:chat_client/src/rust/api/dto_chat.dart' as frb_chat;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;
import 'package:mocktail/mocktail.dart';

class MockRustLibApi extends Mock implements frb_gen.RustLibApi {}

class InMemoryKeyValueSecretStorage implements KeyValueSecretStorage {
  InMemoryKeyValueSecretStorage({String? initialToken}) {
    if (initialToken != null) {
      _store[MobileSecretTokenVault.refreshTokenKey] = initialToken;
    }
  }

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

const AppStoragePaths testDesktopPaths = AppStoragePaths(
  platform: ClientPlatform.linux,
  deviceName: 'test-desktop',
  dbDirPath: '/tmp/chat_test/db',
  mediaCacheDirPath: '/tmp/chat_test/media_cache',
);

const AppStoragePaths testAndroidPaths = AppStoragePaths(
  platform: ClientPlatform.android,
  deviceName: 'test-android',
  dbDirPath: '/tmp/chat_test_mobile/db',
  mediaCacheDirPath: '/tmp/chat_test_mobile/media_cache',
);

const frb_auth.AuthSessionDto sampleOfflineFrbSession = frb_auth.AuthSessionDto(
  user: frb_auth.UserProfileDto(
    id: 'u-local-1',
    username: 'lan',
    displayName: 'Lan Offline',
  ),
  deviceId: 'dev-offline-1',
);

frb_chat.ConversationSummaryDto sampleOfflineFrbConversation() {
  return frb_chat.ConversationSummaryDto(
    id: 'conv-offline-1',
    isGroup: false,
    title: 'Hội thoại Ngoại tuyến',
    unreadCount: 0,
    lastMessagePreview: 'Đọc lịch sử SQLite không cần mạng',
    lastMessageAtMs: 1700000100,
    currentEpoch: 1,
    serverHeadSeq: BigInt.from(12),
    lastReadSeqId: BigInt.from(12),
  );
}

frb_chat.ConversationSummaryDto sampleFrbConversation({String id = 'conv-1'}) {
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

frb_chat.MessageDto sampleFrbMessage({String id = 'srv-1'}) {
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

void registerFrbFallbackValues() {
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
}
