import 'dart:async';

import 'package:chat_client/entities/message/message_timeline.dart';
import 'package:chat_client/entities/storage/storage_backup_gateway.dart';
import 'package:chat_client/features/chat/chat_room_state.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/media_cache_state.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_events.dart';
import 'package:chat_client/shared/sdk/sdk_media_extensions.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

final chatRoomProvider = NotifierProvider.autoDispose
    .family<ChatRoomController, ChatRoomState, ChatRoomArgs>(ChatRoomController.new);

/// Controls chat room message loading, outbox sends/retries, edits, revokes, and media streaming.
class ChatRoomController extends Notifier<ChatRoomState> {
  ChatRoomController(this.args);

  final ChatRoomArgs args;
  final Set<String> _inFlightThumbnails = <String>{};
  final Set<String> _cancelledTransferIds = <String>{};

  @override
  ChatRoomState build() {
    ref.listen<AsyncValue<CoreEvent>>(coreEventsProvider, (_, next) {
      if (next case AsyncData<CoreEvent>(value: final event)) {
        _handleEvent(event);
      }
    });
    ref.listen<int>(mediaCacheEpochProvider, (prev, next) {
      if (prev != null && prev != next) clearCachedMediaPaths();
    });
    unawaited(Future<void>.microtask(_loadInitial));
    return ChatRoomState(highlightedRowId: args.anchorRowId);
  }

  /// Clears cached local media and thumbnail paths after storage cleanup eviction.
  void clearCachedMediaPaths() {
    if (state.downloadedMediaPaths.isEmpty && state.thumbnailPaths.isEmpty) return;
    state = state.withoutCachedMediaPaths();
  }

  Future<void> loadOlderMessages() async {
    if (state.isLoadingMore || !state.hasMoreOlder || state.messages.isEmpty) {
      return;
    }
    state = state.copyWith(isLoadingMore: true);
    try {
      final oldestRowId = state.messages.first.localRowId;
      final older = await ref.read(chatCoreSdkProvider).getMessagesPage(
            conversationId: args.conversationId,
            direction: PageDirection.before,
            limit: 50,
            anchorRowId: oldestRowId,
          );
      if (!ref.mounted) return;
      state = state.copyWith(
        messages: mergeAndSortMessages(<MessageDto>[...older, ...state.messages]),
        isLoadingMore: false,
        hasMoreOlder: older.length >= 50,
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(isLoadingMore: false, errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<void> sendTextMessage(String text) async {
    final trimmed = text.trim();
    if (trimmed.isEmpty) return;
    try {
      final sent = await ref
          .read(chatCoreSdkProvider)
          .sendTextMessage(conversationId: args.conversationId, bodyText: trimmed);
      if (!ref.mounted) return;
      state = state.copyWith(
        messages: mergeAndSortMessages(<MessageDto>[...state.messages, sent]),
        clearError: true,
      );
    } on Object catch (error) {
      if (ref.mounted) state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<void> retryOutboxMessage(String clientMsgId) async {
    try {
      await ref.read(chatCoreSdkProvider).retryOutboxMessage(clientMsgId);
      if (!ref.mounted) return;
      state = state.copyWith(
        messages: markMessageSending(state.messages, clientMsgId),
        clearError: true,
      );
    } on Object catch (error) {
      if (ref.mounted) state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<void> editMessage(String serverMsgId, String newBody) async {
    final trimmed = newBody.trim();
    if (trimmed.isEmpty) return;
    try {
      await ref.read(chatCoreSdkProvider).editMessage(
            conversationId: args.conversationId,
            serverMsgId: serverMsgId,
            newBody: trimmed,
          );
      if (!ref.mounted) return;
      final nowMs = DateTime.now().millisecondsSinceEpoch;
      state = state.copyWith(
        messages: markMessageEdited(state.messages, serverMsgId, trimmed, nowMs),
        clearError: true,
      );
    } on Object catch (error) {
      if (ref.mounted) state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<void> revokeMessage(String serverMsgId) async {
    try {
      await ref
          .read(chatCoreSdkProvider)
          .revokeMessage(conversationId: args.conversationId, serverMsgId: serverMsgId);
      if (!ref.mounted) return;
      final nowMs = DateTime.now().millisecondsSinceEpoch;
      state = state.copyWith(
        messages: markMessageRevoked(state.messages, serverMsgId, nowMs),
        clearError: true,
      );
    } on Object catch (error) {
      if (ref.mounted) state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<bool> sendMediaFile(
    String localFilePath, {
    String? caption,
    bool preserveOriginalQuality = false,
  }) async {
    try {
      final extendedSdk = ref.read(chatMediaExtendedSdkProvider);
      final MessageDto sent;
      if (extendedSdk != null) {
        sent = await extendedSdk.sendMediaFileWithOptions(
          conversationId: args.conversationId,
          localFilePath: localFilePath,
          caption: caption,
          preserveOriginalQuality: preserveOriginalQuality,
        );
      } else {
        sent = await ref.read(chatCoreSdkProvider).sendMediaFile(
              conversationId: args.conversationId,
              localFilePath: localFilePath,
              caption: caption,
            );
      }
      if (ref.mounted) {
        state = state.copyWith(
          messages: mergeAndSortMessages(<MessageDto>[...state.messages, sent]),
          clearError: true,
        );
      }
      return true;
    } on Object catch (error) {
      if (ref.mounted) {
        state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
      }
      return false;
    }
  }

  Future<String?> downloadMedia(String mediaId) async {
    _cancelledTransferIds.remove(mediaId);
    final cached = state.downloadedMediaPaths[mediaId];
    if (cached != null) {
      if (!isEvictedLocalMediaPath(cached)) return cached;
      state = state.withEvictedMediaPath(mediaId, removeFull: true);
    }
    if (state.failedMediaIds.contains(mediaId)) {
      state = state.copyWith(failedMediaIds: Set<String>.of(state.failedMediaIds)..remove(mediaId));
    }
    try {
      final localPath = await ref.read(chatCoreSdkProvider).downloadMediaFile(mediaId);
      if (!ref.mounted) return null;
      state = state.copyWith(
        downloadedMediaPaths: Map<String, String>.of(state.downloadedMediaPaths)
          ..[mediaId] = localPath,
        failedMediaIds: Set<String>.of(state.failedMediaIds)..remove(mediaId),
        clearError: true,
      );
      unawaited(_probeStorageHealthBestEffort());
      return localPath;
    } on Object catch (error) {
      if (ref.mounted) state = state.withMediaError(mediaId, error, surfaceError: true);
      return null;
    }
  }

  Future<String?> loadMediaThumbnail(String mediaId) async {
    if (mediaId.isEmpty || state.mediaExpiredIds.contains(mediaId)) return null;
    final fullCached = state.downloadedMediaPaths[mediaId];
    final thumbCached = state.thumbnailPaths[mediaId];
    var evictFull = false;
    var evictThumb = false;
    if (fullCached != null) {
      if (!isEvictedLocalMediaPath(fullCached)) return fullCached;
      evictFull = true;
    }
    if (thumbCached != null) {
      if (!isEvictedLocalMediaPath(thumbCached)) return thumbCached;
      evictThumb = true;
    }
    if (evictFull || evictThumb) {
      state = state.withEvictedMediaPath(mediaId, removeFull: evictFull, removeThumb: evictThumb);
    }
    if (_inFlightThumbnails.contains(mediaId)) return null;
    final extendedSdk = ref.read(chatMediaExtendedSdkProvider);
    if (extendedSdk == null) return null;

    _inFlightThumbnails.add(mediaId);
    try {
      final thumbPath = await extendedSdk.downloadMediaThumbnail(mediaId);
      if (!ref.mounted) return null;
      state = state.copyWith(
        thumbnailPaths: Map<String, String>.of(state.thumbnailPaths)..[mediaId] = thumbPath,
        failedMediaIds: Set<String>.of(state.failedMediaIds)..remove(mediaId),
      );
      return thumbPath;
    } on Object catch (error) {
      if (ref.mounted) state = state.withMediaError(mediaId, error, surfaceError: false);
      return null;
    } finally {
      _inFlightThumbnails.remove(mediaId);
    }
  }

  Future<bool> cancelMediaTransfer(String mediaId) async {
    _cancelledTransferIds.add(mediaId);
    var canceled = false;
    final extendedSdk = ref.read(chatMediaExtendedSdkProvider);
    if (extendedSdk != null) {
      try {
        canceled = await extendedSdk.cancelMediaTransfer(mediaId);
      } on Object {
        canceled = false;
      }
    }
    if (!canceled) _cancelledTransferIds.remove(mediaId);
    if (!ref.mounted) return canceled;
    if (canceled) {
      final idsToClear = <String>{mediaId};
      for (final msg in state.messages) {
        if (msg.seqId == null && (msg.clientMsgId == mediaId || msg.mediaId == mediaId)) {
          if (msg.clientMsgId != null && msg.clientMsgId!.isNotEmpty) {
            idsToClear.add(msg.clientMsgId!);
          }
          if (msg.mediaId != null && msg.mediaId!.isNotEmpty) idsToClear.add(msg.mediaId!);
        }
      }
      _cancelledTransferIds.addAll(idsToClear);
      state = state.withoutCancelledTransfer(idsToClear, mediaId);
    } else if (state.mediaProgress.containsKey(mediaId)) {
      state = state.copyWith(
        mediaProgress: Map<String, MediaTransferProgressEvent>.of(state.mediaProgress)
          ..remove(mediaId),
      );
    }
    return canceled;
  }

  Future<void> _loadInitial() async {
    try {
      final sdk = ref.read(chatCoreSdkProvider);
      final List<MessageDto> loaded;
      if (args.anchorRowId != null) {
        final older = await sdk.getMessagesPage(
          conversationId: args.conversationId,
          direction: PageDirection.before,
          limit: 25,
          anchorRowId: args.anchorRowId! + 1,
        );
        final newer = await sdk.getMessagesPage(
          conversationId: args.conversationId,
          direction: PageDirection.after,
          limit: 25,
          anchorRowId: args.anchorRowId,
        );
        loaded = mergeAndSortMessages(<MessageDto>[...older, ...newer]);
      } else {
        loaded = mergeAndSortMessages(
          await sdk.getMessagesPage(
            conversationId: args.conversationId,
            direction: PageDirection.before,
            limit: 50,
          ),
        );
      }
      if (!ref.mounted) return;
      state = state.copyWith(
        messages: loaded,
        isLoading: false,
        hasMoreOlder: loaded.length >= 25,
        clearError: true,
      );
      unawaited(_markLatestRead(loaded));
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(isLoading: false, errorMessage: resolveCoreErrorMessage(error));
    }
  }

  void _handleEvent(CoreEvent event) {
    switch (event) {
      case MessageUpsertedEvent(:final message) when message.conversationId == args.conversationId:
        final merged = mergeAndSortMessages(<MessageDto>[...state.messages, message]);
        state = state.copyWith(messages: merged);
        unawaited(_markLatestRead(merged));
      case MessageRevokedEvent(:final conversationId, :final serverMsgId)
          when conversationId == args.conversationId:
        final nowMs = DateTime.now().millisecondsSinceEpoch;
        state = state.copyWith(messages: markMessageRevoked(state.messages, serverMsgId, nowMs));
      case TimelineMarkerInsertedEvent(:final conversationId, :final kind)
          when conversationId == args.conversationId:
        state = state.withTimelineMarker(kind, args.conversationId);
      case ConversationRemovedEvent(:final conversationId)
          when conversationId == args.conversationId:
        state = state.copyWith(conversationRemoved: true);
      case MediaTransferProgressEvent():
        _updateMediaProgress(event);
      default:
        break;
    }
  }

  void _updateMediaProgress(MediaTransferProgressEvent event) {
    if (event.state == MediaTransferStateDto.failed &&
        _cancelledTransferIds.contains(event.mediaId)) {
      return;
    }
    state = state.withMediaProgressEvent(event);
  }

  Future<void> _markLatestRead(List<MessageDto> items) async {
    var maxSeq = 0;
    for (final msg in items) {
      if ((msg.seqId ?? 0) > maxSeq) maxSeq = msg.seqId!;
    }
    if (maxSeq <= 0) return;
    try {
      await ref
          .read(chatCoreSdkProvider)
          .markConversationRead(conversationId: args.conversationId, seqId: maxSeq);
    } on Object {
      // Non-fatal background ack.
    }
  }

  Future<void> _probeStorageHealthBestEffort() async {
    try {
      await ref.read(storageBackupGatewayProvider).getStorageHealth();
    } on Object {
      // Non-blocking LRU storage check; never fail media downloads or unstubbed mocks.
    }
  }
}
