import 'dart:async';

import 'package:chat_client/core/sdk_interface.dart';
import 'package:chat_client/features/auth/auth_controller.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

class ChatRoomArgs {
  const ChatRoomArgs({
    required this.conversationId,
    this.anchorRowId,
  });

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
    );
  }
}

/// Injectable local file-path picker for Media Upload (`US-012`: path-only across FFI).
final mediaFilePathPickerProvider = Provider<Future<String?> Function(BuildContext)>((ref) {
  return (context) {
    return showDialog<String>(
      context: context,
      builder: (_) => const _MediaPathPickerDialog(),
    );
  };
});

class _MediaPathPickerDialog extends StatefulWidget {
  const _MediaPathPickerDialog();

  @override
  State<_MediaPathPickerDialog> createState() => _MediaPathPickerDialogState();
}

class _MediaPathPickerDialogState extends State<_MediaPathPickerDialog> {
  final _controller = TextEditingController();

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Chọn đường dẫn tệp đính kèm'),
      content: TextField(
        controller: _controller,
        decoration: const InputDecoration(
          labelText: 'Đường dẫn tệp cục bộ',
          hintText: '/path/to/image.jpg',
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Hủy'),
        ),
        FilledButton(
          onPressed: () {
            final path = _controller.text.trim();
            Navigator.of(context).pop(path.isEmpty ? null : path);
          },
          child: const Text('Gửi'),
        ),
      ],
    );
  }
}

final chatRoomProvider =
    NotifierProvider.autoDispose.family<ChatRoomController, ChatRoomState, ChatRoomArgs>(
  ChatRoomController.new,
);

class ChatRoomController extends Notifier<ChatRoomState> {
  ChatRoomController(this.args);

  final ChatRoomArgs args;

  @override
  ChatRoomState build() {
    ref.listen<AsyncValue<CoreEvent>>(coreEventsProvider, (_, next) {
      if (next case AsyncData<CoreEvent>(value: final event)) {
        _handleEvent(event);
      }
    });
    unawaited(Future<void>.microtask(_loadInitial));
    return ChatRoomState(highlightedRowId: args.anchorRowId);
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
        loaded = _mergeAndSort(<MessageDto>[...older, ...newer]);
      } else {
        loaded = _mergeAndSort(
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
      state = state.copyWith(
        isLoading: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
    }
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
        messages: _mergeAndSort(<MessageDto>[...older, ...state.messages]),
        isLoadingMore: false,
        hasMoreOlder: older.length >= 50,
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(
        isLoadingMore: false,
        errorMessage: resolveCoreErrorMessage(error),
      );
    }
  }

  void _handleEvent(CoreEvent event) {
    switch (event) {
      case MessageUpsertedEvent(:final message) when message.conversationId == args.conversationId:
        final merged = _mergeAndSort(<MessageDto>[...state.messages, message]);
        state = state.copyWith(messages: merged);
        unawaited(_markLatestRead(merged));
      case MessageRevokedEvent(:final conversationId, :final serverMsgId)
          when conversationId == args.conversationId:
        final nowMs = DateTime.now().millisecondsSinceEpoch;
        final updated = state.messages.map((msg) {
          if (msg.serverMsgId == serverMsgId) {
            return MessageDto(
              localRowId: msg.localRowId,
              serverMsgId: msg.serverMsgId,
              clientMsgId: msg.clientMsgId,
              conversationId: msg.conversationId,
              senderId: msg.senderId,
              msgType: msg.msgType,
              timelineEpoch: msg.timelineEpoch,
              seqId: msg.seqId,
              seqSubOrder: msg.seqSubOrder,
              replyToMsgId: msg.replyToMsgId,
              sendStatus: msg.sendStatus,
              createdAtMs: msg.createdAtMs,
              editedAtMs: msg.editedAtMs,
              revokedAtMs: nowMs,
            );
          }
          return msg;
        }).toList();
        state = state.copyWith(messages: updated);
      case TimelineMarkerInsertedEvent(:final conversationId, :final kind)
          when conversationId == args.conversationId:
        final last = state.messages.isNotEmpty ? state.messages.last : null;
        if (last?.markerKind == kind) {
          return;
        }
        final nextRowId = state.messages.isEmpty ? -1 : state.messages.last.localRowId - 1000000;
        final markerMsg = MessageDto(
          localRowId: nextRowId,
          conversationId: args.conversationId,
          senderId: 'system',
          seqSubOrder: 1,
          sendStatus: 'SENT',
          createdAtMs: DateTime.now().millisecondsSinceEpoch,
          markerKind: kind,
        );
        state = state.copyWith(messages: <MessageDto>[...state.messages, markerMsg]);
      case ConversationRemovedEvent(:final conversationId)
          when conversationId == args.conversationId:
        state = state.copyWith(conversationRemoved: true);
      case MediaTransferProgressEvent():
        final nextProgress = Map<String, MediaTransferProgressEvent>.of(state.mediaProgress)
          ..[event.mediaId] = event;
        final nextPaths = Map<String, String>.of(state.downloadedMediaPaths);
        if (event.state == MediaTransferStateDto.completed && event.localPath != null) {
          nextPaths[event.mediaId] = event.localPath!;
        }
        state = state.copyWith(
          mediaProgress: nextProgress,
          downloadedMediaPaths: nextPaths,
        );
      default:
        break;
    }
  }

  List<MessageDto> _mergeAndSort(List<MessageDto> items) {
    final byKey = <String, MessageDto>{};
    for (final msg in items) {
      final key = msg.clientMsgId ?? msg.serverMsgId ?? 'row:${msg.localRowId}';
      byKey[key] = msg;
    }
    final result = byKey.values.toList();
    result.sort((a, b) {
      final epochCmp = a.timelineEpoch.compareTo(b.timelineEpoch);
      if (epochCmp != 0) return epochCmp;
      final aSeq = a.seqId ?? 1 << 50;
      final bSeq = b.seqId ?? 1 << 50;
      final seqCmp = aSeq.compareTo(bSeq);
      if (seqCmp != 0) return seqCmp;
      final subCmp = a.seqSubOrder.compareTo(b.seqSubOrder);
      if (subCmp != 0) return subCmp;
      return a.createdAtMs.compareTo(b.createdAtMs);
    });
    return result;
  }

  Future<void> _markLatestRead(List<MessageDto> items) async {
    var maxSeq = 0;
    for (final msg in items) {
      final seq = msg.seqId;
      if (seq != null && seq > maxSeq) {
        maxSeq = seq;
      }
    }
    if (maxSeq <= 0) return;
    try {
      await ref.read(chatCoreSdkProvider).markConversationRead(
            conversationId: args.conversationId,
            seqId: maxSeq,
          );
    } on Object {
      // Non-fatal background ack.
    }
  }

  Future<void> sendTextMessage(String text) async {
    final trimmed = text.trim();
    if (trimmed.isEmpty) return;
    try {
      final sent = await ref.read(chatCoreSdkProvider).sendTextMessage(
            conversationId: args.conversationId,
            bodyText: trimmed,
          );
      if (!ref.mounted) return;
      state = state.copyWith(
        messages: _mergeAndSort(<MessageDto>[...state.messages, sent]),
        clearError: true,
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<void> retryOutboxMessage(String clientMsgId) async {
    try {
      await ref.read(chatCoreSdkProvider).retryOutboxMessage(clientMsgId);
      if (!ref.mounted) return;
      final updated = state.messages.map((msg) {
        if (msg.clientMsgId == clientMsgId) {
          return MessageDto(
            localRowId: msg.localRowId,
            serverMsgId: msg.serverMsgId,
            clientMsgId: msg.clientMsgId,
            conversationId: msg.conversationId,
            senderId: msg.senderId,
            msgType: msg.msgType,
            timelineEpoch: msg.timelineEpoch,
            seqId: msg.seqId,
            seqSubOrder: msg.seqSubOrder,
            bodyText: msg.bodyText,
            mediaId: msg.mediaId,
            media: msg.media,
            replyToMsgId: msg.replyToMsgId,
            sendStatus: 'SENDING',
            createdAtMs: msg.createdAtMs,
            editedAtMs: msg.editedAtMs,
            revokedAtMs: msg.revokedAtMs,
            systemEvent: msg.systemEvent,
            markerKind: msg.markerKind,
          );
        }
        return msg;
      }).toList();
      state = state.copyWith(messages: updated, clearError: true);
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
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
      final updated = state.messages.map((msg) {
        if (msg.serverMsgId == serverMsgId) {
          return MessageDto(
            localRowId: msg.localRowId,
            serverMsgId: msg.serverMsgId,
            clientMsgId: msg.clientMsgId,
            conversationId: msg.conversationId,
            senderId: msg.senderId,
            msgType: msg.msgType,
            timelineEpoch: msg.timelineEpoch,
            seqId: msg.seqId,
            seqSubOrder: msg.seqSubOrder,
            bodyText: trimmed,
            mediaId: msg.mediaId,
            media: msg.media,
            replyToMsgId: msg.replyToMsgId,
            sendStatus: msg.sendStatus,
            createdAtMs: msg.createdAtMs,
            editedAtMs: nowMs,
            revokedAtMs: msg.revokedAtMs,
            systemEvent: msg.systemEvent,
            markerKind: msg.markerKind,
          );
        }
        return msg;
      }).toList();
      state = state.copyWith(messages: updated, clearError: true);
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<void> revokeMessage(String serverMsgId) async {
    try {
      await ref.read(chatCoreSdkProvider).revokeMessage(
            conversationId: args.conversationId,
            serverMsgId: serverMsgId,
          );
      if (!ref.mounted) return;
      final nowMs = DateTime.now().millisecondsSinceEpoch;
      final updated = state.messages.map((msg) {
        if (msg.serverMsgId == serverMsgId) {
          return MessageDto(
            localRowId: msg.localRowId,
            serverMsgId: msg.serverMsgId,
            clientMsgId: msg.clientMsgId,
            conversationId: msg.conversationId,
            senderId: msg.senderId,
            msgType: msg.msgType,
            timelineEpoch: msg.timelineEpoch,
            seqId: msg.seqId,
            seqSubOrder: msg.seqSubOrder,
            replyToMsgId: msg.replyToMsgId,
            sendStatus: msg.sendStatus,
            createdAtMs: msg.createdAtMs,
            editedAtMs: msg.editedAtMs,
            revokedAtMs: nowMs,
          );
        }
        return msg;
      }).toList();
      state = state.copyWith(messages: updated, clearError: true);
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<void> sendMediaFile(String localFilePath, {String? caption}) async {
    try {
      final sent = await ref.read(chatCoreSdkProvider).sendMediaFile(
            conversationId: args.conversationId,
            localFilePath: localFilePath,
            caption: caption,
          );
      if (!ref.mounted) return;
      state = state.copyWith(
        messages: _mergeAndSort(<MessageDto>[...state.messages, sent]),
        clearError: true,
      );
    } on Object catch (error) {
      if (!ref.mounted) return;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
    }
  }

  Future<String?> downloadMedia(String mediaId) async {
    try {
      final localPath = await ref.read(chatCoreSdkProvider).downloadMediaFile(mediaId);
      if (!ref.mounted) return null;
      final nextPaths = Map<String, String>.of(state.downloadedMediaPaths)..[mediaId] = localPath;
      state = state.copyWith(downloadedMediaPaths: nextPaths, clearError: true);
      return localPath;
    } on CoreError catch (error) {
      if (!ref.mounted) return null;
      if (error.code == CoreErrorCode.mediaExpired) {
        final nextExpired = Set<String>.of(state.mediaExpiredIds)..add(mediaId);
        state = state.copyWith(
          mediaExpiredIds: nextExpired,
          errorMessage: resolveCoreErrorMessage(error),
        );
      } else {
        state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
      }
      return null;
    } on Object catch (error) {
      if (!ref.mounted) return null;
      state = state.copyWith(errorMessage: resolveCoreErrorMessage(error));
      return null;
    }
  }
}
