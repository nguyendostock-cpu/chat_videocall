import 'package:chat_client/shared/sdk/sdk_bridge_provider.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/src/rust/api/dto_chat.dart' as frb_chat;
import 'package:flutter_test/flutter_test.dart';
import 'package:mocktail/mocktail.dart';

import '../support/frb_sdk_fixtures.dart';

void main() {
  setUpAll(registerFrbFallbackValues);

  group('FrbChatCoreSdk conversations, messages, FTS5 & media streaming', () {
    late MockRustLibApi mockApi;
    late FrbChatCoreSdk sdk;

    setUp(() {
      mockApi = MockRustLibApi();
      sdk = FrbChatCoreSdk(api: mockApi);
    });

    test('should map all conversation, RBAC, messaging, FTS5 & media methods', () async {
      // Arrange
      final conv = sampleFrbConversation();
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
      final msg = sampleFrbMessage();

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
}
