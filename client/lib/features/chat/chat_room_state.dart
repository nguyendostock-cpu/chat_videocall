import 'package:chat_client/shared/sdk/media_cache_state.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_events.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';

/// Route arguments identifying a chat room timeline and optional anchored search hit.
class ChatRoomArgs {
  const ChatRoomArgs({required this.conversationId, this.anchorRowId});

  final String conversationId;
  final int? anchorRowId;

  @override
  bool operator ==(Object other) {
    return other is ChatRoomArgs &&
        other.conversationId == conversationId &&
        other.anchorRowId == anchorRowId;
  }

  @override
  int get hashCode => Object.hash(conversationId, anchorRowId);
}

/// Immutable timeline, pagination, and media-transfer state for a chat room.
class ChatRoomState {
  const ChatRoomState({
    this.messages = const <MessageDto>[],
    this.isLoading = true,
    this.isLoadingMore = false,
    this.hasMoreOlder = true,
    this.highlightedRowId,
    this.conversationRemoved = false,
    this.errorMessage,
    this.mediaProgress = const <String, MediaTransferProgressEvent>{},
    this.mediaExpiredIds = const <String>{},
    this.downloadedMediaPaths = const <String, String>{},
    this.thumbnailPaths = const <String, String>{},
    this.failedMediaIds = const <String>{},
  });

  final List<MessageDto> messages;
  final bool isLoading;
  final bool isLoadingMore;
  final bool hasMoreOlder;
  final int? highlightedRowId;
  final bool conversationRemoved;
  final String? errorMessage;
  final Map<String, MediaTransferProgressEvent> mediaProgress;
  final Set<String> mediaExpiredIds;
  final Map<String, String> downloadedMediaPaths;
  final Map<String, String> thumbnailPaths;
  final Set<String> failedMediaIds;

  ChatRoomState copyWith({
    List<MessageDto>? messages,
    bool? isLoading,
    bool? isLoadingMore,
    bool? hasMoreOlder,
    int? highlightedRowId,
    bool? conversationRemoved,
    String? errorMessage,
    bool clearError = false,
    Map<String, MediaTransferProgressEvent>? mediaProgress,
    Set<String>? mediaExpiredIds,
    Map<String, String>? downloadedMediaPaths,
    Map<String, String>? thumbnailPaths,
    Set<String>? failedMediaIds,
  }) {
    return ChatRoomState(
      messages: messages ?? this.messages,
      isLoading: isLoading ?? this.isLoading,
      isLoadingMore: isLoadingMore ?? this.isLoadingMore,
      hasMoreOlder: hasMoreOlder ?? this.hasMoreOlder,
      highlightedRowId: highlightedRowId ?? this.highlightedRowId,
      conversationRemoved: conversationRemoved ?? this.conversationRemoved,
      errorMessage: clearError ? null : (errorMessage ?? this.errorMessage),
      mediaProgress: mediaProgress ?? this.mediaProgress,
      mediaExpiredIds: mediaExpiredIds ?? this.mediaExpiredIds,
      downloadedMediaPaths: downloadedMediaPaths ?? this.downloadedMediaPaths,
      thumbnailPaths: thumbnailPaths ?? this.thumbnailPaths,
      failedMediaIds: failedMediaIds ?? this.failedMediaIds,
    );
  }

  /// Returns a copy with any unconfirmed (`seqId == null`) pending message matching [primaryId]
  /// and all associated transfer/cache tracking entries for [idsToClear] removed.
  ChatRoomState withoutCancelledTransfer(Set<String> idsToClear, String primaryId) {
    final nextMessages = messages
        .where(
          (msg) =>
              !(msg.seqId == null && (msg.clientMsgId == primaryId || msg.mediaId == primaryId)),
        )
        .toList();
    final nextProgress = Map<String, MediaTransferProgressEvent>.of(mediaProgress)
      ..removeWhere((key, _) => idsToClear.contains(key));
    final nextDownloaded = Map<String, String>.of(downloadedMediaPaths)
      ..removeWhere((key, _) => idsToClear.contains(key));
    final nextThumbs = Map<String, String>.of(thumbnailPaths)
      ..removeWhere((key, _) => idsToClear.contains(key));
    final nextFailed = Set<String>.of(failedMediaIds)..removeAll(idsToClear);
    return copyWith(
      messages: nextMessages,
      mediaProgress: nextProgress,
      downloadedMediaPaths: nextDownloaded,
      thumbnailPaths: nextThumbs,
      failedMediaIds: nextFailed,
    );
  }

  /// Clears all cached local media and thumbnail paths after storage cleanup eviction.
  ChatRoomState withoutCachedMediaPaths() {
    return copyWith(
      downloadedMediaPaths: const <String, String>{},
      thumbnailPaths: const <String, String>{},
    );
  }

  /// Evicts stale local full-media and/or thumbnail cache paths for [mediaId].
  ChatRoomState withEvictedMediaPath(
    String mediaId, {
    bool removeFull = false,
    bool removeThumb = false,
  }) {
    final nextDownloaded = removeFull && downloadedMediaPaths.containsKey(mediaId)
        ? (Map<String, String>.of(downloadedMediaPaths)..remove(mediaId))
        : downloadedMediaPaths;
    final nextThumbs = removeThumb && thumbnailPaths.containsKey(mediaId)
        ? (Map<String, String>.of(thumbnailPaths)..remove(mediaId))
        : thumbnailPaths;
    return copyWith(downloadedMediaPaths: nextDownloaded, thumbnailPaths: nextThumbs);
  }

  /// Applies a [MediaTransferProgressEvent], guarding `downloadedMediaPaths` against thumbnails.
  ChatRoomState withMediaProgressEvent(MediaTransferProgressEvent event) {
    final nextProgress = Map<String, MediaTransferProgressEvent>.of(mediaProgress)
      ..[event.mediaId] = event;
    final nextPaths = Map<String, String>.of(downloadedMediaPaths);
    final nextFailed = Set<String>.of(failedMediaIds);
    if (event.state == MediaTransferStateDto.failed) {
      nextFailed.add(event.mediaId);
    } else {
      nextFailed.remove(event.mediaId);
      final localPath = event.localPath;
      if (event.state == MediaTransferStateDto.completed &&
          localPath != null &&
          localPath.isNotEmpty &&
          !isThumbnailCachePath(localPath)) {
        nextPaths[event.mediaId] = localPath;
      }
    }
    return copyWith(
      mediaProgress: nextProgress,
      downloadedMediaPaths: nextPaths,
      failedMediaIds: nextFailed,
    );
  }

  /// Records a media error or expiration for [mediaId].
  ChatRoomState withMediaError(String mediaId, Object error, {required bool surfaceError}) {
    final isExpired = error is CoreError && error.code == CoreErrorCode.mediaExpired;
    final nextExpired =
        isExpired ? (Set<String>.of(mediaExpiredIds)..add(mediaId)) : mediaExpiredIds;
    final nextFailed = Set<String>.of(failedMediaIds);
    if (isExpired) {
      nextFailed.remove(mediaId);
    } else {
      nextFailed.add(mediaId);
    }
    return copyWith(
      mediaExpiredIds: nextExpired,
      failedMediaIds: nextFailed,
      errorMessage: surfaceError ? resolveCoreErrorMessage(error) : null,
    );
  }

  /// Appends a synthetic [TimelineMarkerKind] separator unless already present at the tail.
  ChatRoomState withTimelineMarker(TimelineMarkerKind kind, String conversationId) {
    final last = messages.isNotEmpty ? messages.last : null;
    if (last?.markerKind == kind) return this;
    final nextRowId = messages.isEmpty ? -1 : messages.last.localRowId - 1000000;
    final markerMsg = MessageDto(
      localRowId: nextRowId,
      conversationId: conversationId,
      senderId: 'system',
      seqSubOrder: 1,
      sendStatus: 'SENT',
      createdAtMs: DateTime.now().millisecondsSinceEpoch,
      markerKind: kind,
    );
    return copyWith(messages: <MessageDto>[...messages, markerMsg]);
  }
}
