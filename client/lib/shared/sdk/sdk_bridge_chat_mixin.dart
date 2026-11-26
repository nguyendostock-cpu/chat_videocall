import 'package:chat_client/shared/sdk/sdk_bridge_mappers.dart';
import 'package:chat_client/shared/sdk/sdk_interface.dart';
import 'package:chat_client/shared/sdk/sdk_media_extensions.dart';
import 'package:chat_client/src/rust/api/dto_chat.dart' as frb_chat;
import 'package:chat_client/src/rust/frb_generated.dart' as frb_gen;

/// Conversations, messaging, FTS5 search, and media streaming methods for [FrbChatCoreSdk].
mixin FrbChatOperationsMixin implements ChatMediaExtendedSdk {
  frb_gen.RustLibApi get frbApi;

  Future<T> guardFrbCall<T>(Future<T> Function() action);

  // 3. Conversations, Messaging, Outbox & FTS5 Vietnamese Search

  Future<List<ConversationSummaryDto>> listConversations({required int limit, int? beforeMs}) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiConversationsListConversations(
        limit: limit,
        beforeMs: beforeMs,
      );
      return raw.map(fromFrbConversationSummary).toList();
    });
  }

  Future<ConversationSummaryDto> createConversation({
    required bool isGroup,
    required List<String> memberUserIds,
    String? title,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiConversationsCreateConversation(
        req: frb_chat.CreateConversationInput(
          isGroup: isGroup,
          title: title,
          memberUserIds: memberUserIds,
        ),
      );
      return fromFrbConversationSummary(raw);
    });
  }

  Future<ConversationDetailDto> getConversationDetails(String conversationId) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiConversationsGetConversationDetails(convId: conversationId);
      return fromFrbConversationDetail(raw);
    });
  }

  Future<ConversationSummaryDto> updateConversation({
    required String conversationId,
    String? title,
    String? avatarFilePath,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiConversationsUpdateConversation(
        convId: conversationId,
        title: title,
        avatarFilePath: avatarFilePath,
      );
      return fromFrbConversationSummary(raw);
    });
  }

  Future<ConversationDetailDto> addConversationMembers({
    required String conversationId,
    required List<String> userIds,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiConversationsAddConversationMembers(
        convId: conversationId,
        userIds: userIds,
      );
      return fromFrbConversationDetail(raw);
    });
  }

  Future<void> updateMemberRole({
    required String conversationId,
    required String userId,
    required MemberRoleDto role,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiConversationsUpdateMemberRole(
        convId: conversationId,
        userId: userId,
        role: toFrbMemberRole(role),
      ),
    );
  }

  Future<void> removeMember({
    required String conversationId,
    required String userId,
    String? successorId,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiConversationsRemoveMember(
        convId: conversationId,
        userId: userId,
        successorId: successorId,
      ),
    );
  }

  Future<List<MessageDto>> getMessagesPage({
    required String conversationId,
    required PageDirection direction,
    required int limit,
    int? anchorRowId,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiMessagesGetMessagesPage(
        convId: conversationId,
        anchorRowid: anchorRowId,
        direction: toFrbPageDirection(direction),
        limit: limit,
      );
      return raw.map(fromFrbMessage).toList();
    });
  }

  Future<MessageDto> sendTextMessage({
    required String conversationId,
    required String bodyText,
    String? replyToMsgId,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiMessagesSendTextMessage(
        convId: conversationId,
        bodyText: bodyText,
        replyToMsgId: replyToMsgId,
      );
      return fromFrbMessage(raw);
    });
  }

  Future<void> retryOutboxMessage(String clientMsgId) {
    return guardFrbCall(() => frbApi.crateApiMessagesRetryOutboxMessage(clientMsgId: clientMsgId));
  }

  Future<void> editMessage({
    required String conversationId,
    required String serverMsgId,
    required String newBody,
  }) {
    return guardFrbCall(
      () => frbApi.crateApiMessagesEditMessage(
        convId: conversationId,
        serverMsgId: serverMsgId,
        newBody: newBody,
      ),
    );
  }

  Future<void> revokeMessage({required String conversationId, required String serverMsgId}) {
    return guardFrbCall(
      () => frbApi.crateApiMessagesRevokeMessage(convId: conversationId, serverMsgId: serverMsgId),
    );
  }

  Future<void> markConversationRead({required String conversationId, required int seqId}) {
    return guardFrbCall(
      () => frbApi.crateApiMessagesMarkConversationRead(
        convId: conversationId,
        seqId: BigInt.from(seqId),
      ),
    );
  }

  Future<List<FtsSearchHitDto>> searchMessagesFts({
    required String query,
    required int limit,
    required int offset,
    String? conversationId,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiMessagesSearchMessagesFts(
        query: query,
        convId: conversationId,
        limit: limit,
        offset: offset,
      );
      return raw.map(fromFrbFtsSearchHit).toList();
    });
  }

  // 4. Media File-Path Streaming

  Future<MessageDto> sendMediaFile({
    required String conversationId,
    required String localFilePath,
    String? caption,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiMediaSendMediaFile(
        convId: conversationId,
        localFilePath: localFilePath,
        caption: caption,
      );
      return fromFrbMessage(raw);
    });
  }

  @override
  Future<MessageDto> sendMediaFileWithOptions({
    required String conversationId,
    required String localFilePath,
    required bool preserveOriginalQuality,
    String? caption,
  }) {
    return guardFrbCall(() async {
      final raw = await frbApi.crateApiMediaSendMediaFileWithOptions(
        convId: conversationId,
        localFilePath: localFilePath,
        caption: caption,
        preserveOriginalQuality: preserveOriginalQuality,
      );
      return fromFrbMessage(raw);
    });
  }

  Future<String> downloadMediaFile(String mediaId) {
    return guardFrbCall(() => frbApi.crateApiMediaDownloadMediaFile(mediaId: mediaId));
  }

  @override
  Future<String> downloadMediaThumbnail(String mediaId) {
    return guardFrbCall(() => frbApi.crateApiMediaDownloadMediaThumbnail(mediaId: mediaId));
  }

  @override
  Future<bool> cancelMediaTransfer(String transferId) {
    return guardFrbCall(() => frbApi.crateApiMediaCancelMediaTransfer(transferId: transferId));
  }

  Future<int> evictMediaCacheLru(int targetFreeBytes) {
    return guardFrbCall(() async {
      final freed = await frbApi.crateApiMediaEvictMediaCacheLru(
        targetFreeBytes: BigInt.from(targetFreeBytes),
      );
      return freed.toInt();
    });
  }
}
