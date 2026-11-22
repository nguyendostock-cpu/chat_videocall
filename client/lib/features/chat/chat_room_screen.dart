import 'dart:async';

import 'package:chat_client/core/l10n_keys.dart';
import 'package:chat_client/core/sdk_interface.dart';
import 'package:chat_client/features/auth/auth_controller.dart';
import 'package:chat_client/features/chat/chat_room_controller.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class ChatRoomScreen extends ConsumerStatefulWidget {
  const ChatRoomScreen({
    required this.conversationId,
    this.anchorRowId,
    super.key,
  });

  final String conversationId;
  final int? anchorRowId;

  @override
  ConsumerState<ChatRoomScreen> createState() => _ChatRoomScreenState();
}

class _ChatRoomScreenState extends ConsumerState<ChatRoomScreen> {
  final _messageController = TextEditingController();

  ChatRoomArgs get _args => ChatRoomArgs(
        conversationId: widget.conversationId,
        anchorRowId: widget.anchorRowId,
      );

  @override
  void dispose() {
    _messageController.dispose();
    super.dispose();
  }

  Future<void> _sendText() async {
    final text = _messageController.text;
    if (text.trim().isEmpty) return;
    _messageController.clear();
    await ref.read(chatRoomProvider(_args).notifier).sendTextMessage(text);
  }

  Future<void> _pickAndSendMedia() async {
    final picker = ref.read(mediaFilePathPickerProvider);
    final filePath = await picker(context);
    if (!mounted || filePath == null || filePath.trim().isEmpty) return;
    await ref.read(chatRoomProvider(_args).notifier).sendMediaFile(filePath.trim());
  }

  Future<void> _openEditDialog(MessageDto msg) async {
    final serverMsgId = msg.serverMsgId;
    if (serverMsgId == null) return;
    final newBody = await showDialog<String>(
      context: context,
      builder: (_) => _EditMessageDialog(initialBody: msg.bodyText ?? ''),
    );
    if (!mounted || newBody == null) return;
    await ref.read(chatRoomProvider(_args).notifier).editMessage(serverMsgId, newBody);
  }

  Future<void> _openMediaViewer(MessageDto msg) async {
    final mediaId = msg.mediaId ?? msg.media?.mediaId;
    if (mediaId == null) return;

    final controller = ref.read(chatRoomProvider(_args).notifier);
    final localPath = await controller.downloadMedia(mediaId);
    if (!mounted) return;

    final isExpired = ref.read(chatRoomProvider(_args)).mediaExpiredIds.contains(mediaId);
    await showDialog<void>(
      context: context,
      builder: (dialogContext) {
        return AlertDialog(
          title: Text(msg.media?.fileName ?? 'Tệp đính kèm'),
          content: isExpired
              ? Text(L10nKeys.resolve(L10nKeys.errorMediaExpired))
              : Text(
                  localPath != null
                      ? 'Đã tải về bộ nhớ đệm: $localPath'
                      : 'Không thể tải tệp đính kèm.',
                ),
          actions: <Widget>[
            TextButton(
              onPressed: () => Navigator.of(dialogContext).pop(),
              child: const Text('Đóng'),
            ),
          ],
        );
      },
    );
  }

  String _formatSystemEvent(ConversationEventDto event) {
    return switch (event.eventKind) {
      'CREATED' => 'Cuộc trò chuyện đã được tạo',
      'UPDATED' => event.newTitle != null
          ? 'Tên nhóm đã đổi thành "${event.newTitle}"'
          : 'Thông tin nhóm đã được cập nhật',
      'MEMBER_ADDED' => '${event.targetUserId} đã được thêm vào nhóm',
      'MEMBER_REMOVED' => '${event.targetUserId} đã rời hoặc bị xóa khỏi nhóm',
      'ROLE_CHANGED' =>
        'Vai trò của ${event.targetUserId} đổi thành ${event.newRole?.name ?? 'member'}',
      _ => 'Sự kiện nhóm: ${event.eventKind}',
    };
  }

  @override
  Widget build(BuildContext context) {
    final provider = chatRoomProvider(_args);
    final isLoading = ref.watch(provider.select((s) => s.isLoading));
    final messages = ref.watch(provider.select((s) => s.messages));
    final errorMessage = ref.watch(provider.select((s) => s.errorMessage));
    final highlightedRowId = ref.watch(provider.select((s) => s.highlightedRowId));
    final conversationRemoved = ref.watch(provider.select((s) => s.conversationRemoved));
    final mediaExpiredIds = ref.watch(provider.select((s) => s.mediaExpiredIds));
    final hasMoreOlder = ref.watch(provider.select((s) => s.hasMoreOlder));
    final isLoadingMore = ref.watch(provider.select((s) => s.isLoadingMore));
    final currentUserId = ref.watch(authSessionProvider)?.user.id;

    return Scaffold(
      appBar: AppBar(
        title: Text('Phòng ${widget.conversationId}'),
        actions: <Widget>[
          IconButton(
            tooltip: 'Tìm trong phòng',
            onPressed: () => context.push('/search?conversationId=${widget.conversationId}'),
            icon: const Icon(Icons.search),
          ),
          IconButton(
            tooltip: 'Chi tiết nhóm',
            onPressed: () => context.push('/conversations/${widget.conversationId}/details'),
            icon: const Icon(Icons.info_outline),
          ),
        ],
      ),
      body: Column(
        children: <Widget>[
          if (conversationRemoved)
            MaterialBanner(
              content: const Text('Bạn không còn là thành viên của cuộc trò chuyện này.'),
              actions: <Widget>[
                TextButton(
                  onPressed: () => context.pop(),
                  child: const Text('Quay lại'),
                ),
              ],
            ),
          if (errorMessage != null)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
              child: Text(
                errorMessage,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ),
          Expanded(
            child: isLoading
                ? const Center(child: CircularProgressIndicator())
                : messages.isEmpty
                    ? const Center(child: Text('Chưa có tin nhắn nào.'))
                    : ListView.builder(
                        padding: const EdgeInsets.all(12),
                        itemCount: messages.length + (hasMoreOlder ? 1 : 0),
                        itemBuilder: (context, index) {
                          if (hasMoreOlder && index == 0) {
                            return Center(
                              child: TextButton(
                                onPressed: isLoadingMore
                                    ? null
                                    : () => ref.read(provider.notifier).loadOlderMessages(),
                                child: Text(
                                  isLoadingMore ? 'Đang tải...' : 'Tải tin nhắn cũ hơn',
                                ),
                              ),
                            );
                          }
                          final msgIndex = hasMoreOlder ? index - 1 : index;
                          final msg = messages[msgIndex];
                          return _buildMessageItem(
                            context,
                            msg,
                            currentUserId: currentUserId,
                            isHighlighted: highlightedRowId == msg.localRowId,
                            mediaExpiredIds: mediaExpiredIds,
                          );
                        },
                      ),
          ),
          SafeArea(
            top: false,
            child: Padding(
              padding: const EdgeInsets.all(8),
              child: Row(
                children: <Widget>[
                  IconButton(
                    tooltip: 'Đính kèm tệp',
                    onPressed: conversationRemoved ? null : _pickAndSendMedia,
                    icon: const Icon(Icons.attach_file),
                  ),
                  Expanded(
                    child: TextField(
                      controller: _messageController,
                      enabled: !conversationRemoved,
                      decoration: const InputDecoration(
                        hintText: 'Nhập tin nhắn...',
                        border: OutlineInputBorder(),
                        isDense: true,
                      ),
                      onSubmitted: (_) => _sendText(),
                    ),
                  ),
                  const SizedBox(width: 8),
                  IconButton(
                    tooltip: 'Gửi',
                    onPressed: conversationRemoved ? null : _sendText,
                    icon: const Icon(Icons.send),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildMessageItem(
    BuildContext context,
    MessageDto msg, {
    required String? currentUserId,
    required bool isHighlighted,
    required Set<String> mediaExpiredIds,
  }) {
    if (msg.markerKind != null) {
      final markerText = msg.markerKind == TimelineMarkerKind.syncGapExpired
          ? L10nKeys.resolve(L10nKeys.infoSyncGapExpired)
          : L10nKeys.resolve(L10nKeys.infoSyncEpochReset);
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 8),
        child: Center(
          child: Chip(label: Text(markerText, textAlign: TextAlign.center)),
        ),
      );
    }

    if (msg.msgType == MessageTypeDto.systemGroup || msg.systemEvent != null) {
      final text = msg.systemEvent != null
          ? _formatSystemEvent(msg.systemEvent!)
          : (msg.bodyText ?? 'Sự kiện nhóm');
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 6),
        child: Center(
          child: Chip(label: Text(text, textAlign: TextAlign.center)),
        ),
      );
    }

    final isMine = currentUserId != null && msg.senderId == currentUserId;
    final isRevoked = msg.revokedAtMs != null;
    final isFailed = msg.sendStatus.startsWith('FAILED');
    final isRetryableFailure = msg.sendStatus == 'FAILED';
    final isSending = msg.sendStatus == 'SENDING';
    final mediaId = msg.mediaId ?? msg.media?.mediaId;
    final isMediaExpired = mediaId != null && mediaExpiredIds.contains(mediaId);

    return Align(
      alignment: isMine ? Alignment.centerRight : Alignment.centerLeft,
      child: Card(
        color: isHighlighted
            ? Theme.of(context).colorScheme.tertiaryContainer
            : isMine
                ? Theme.of(context).colorScheme.primaryContainer
                : Theme.of(context).colorScheme.surfaceContainerHighest,
        child: Padding(
          padding: const EdgeInsets.all(10),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              if (isRevoked)
                const Text(
                  'Tin nhắn đã được thu hồi',
                  style: TextStyle(fontStyle: FontStyle.italic),
                )
              else ...<Widget>[
                if (mediaId != null)
                  InkWell(
                    onTap: () => _openMediaViewer(msg),
                    child: Padding(
                      padding: const EdgeInsets.only(bottom: 6),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          const Icon(Icons.insert_drive_file, size: 18),
                          const SizedBox(width: 6),
                          Flexible(
                            child: Text(
                              isMediaExpired
                                  ? L10nKeys.resolve(L10nKeys.errorMediaExpired)
                                  : (msg.media?.fileName ?? 'Tệp: $mediaId'),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                if (msg.bodyText != null && msg.bodyText!.isNotEmpty) Text(msg.bodyText!),
                if (msg.editedAtMs != null)
                  Text(
                    '(đã chỉnh sửa)',
                    style: Theme.of(context).textTheme.labelSmall,
                  ),
              ],
              const SizedBox(height: 4),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  if (isSending)
                    Text(
                      'Đang gửi...',
                      style: Theme.of(context).textTheme.labelSmall,
                    ),
                  if (isFailed) ...<Widget>[
                    Text(
                      'Gửi thất bại',
                      style: Theme.of(context).textTheme.labelSmall?.copyWith(
                            color: Theme.of(context).colorScheme.error,
                          ),
                    ),
                    if (isRetryableFailure && msg.clientMsgId != null)
                      TextButton(
                        onPressed: () {
                          unawaited(
                            ref
                                .read(chatRoomProvider(_args).notifier)
                                .retryOutboxMessage(msg.clientMsgId!),
                          );
                        },
                        child: const Text('Thử lại'),
                      ),
                  ],
                  if (!isRevoked && msg.serverMsgId != null && isMine)
                    PopupMenuButton<String>(
                      iconSize: 16,
                      onSelected: (action) {
                        if (action == 'edit') {
                          unawaited(_openEditDialog(msg));
                        } else if (action == 'revoke') {
                          unawaited(
                            ref
                                .read(chatRoomProvider(_args).notifier)
                                .revokeMessage(msg.serverMsgId!),
                          );
                        }
                      },
                      itemBuilder: (_) => const <PopupMenuEntry<String>>[
                        PopupMenuItem<String>(value: 'edit', child: Text('Chỉnh sửa')),
                        PopupMenuItem<String>(value: 'revoke', child: Text('Thu hồi')),
                      ],
                    ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _EditMessageDialog extends StatefulWidget {
  const _EditMessageDialog({required this.initialBody});

  final String initialBody;

  @override
  State<_EditMessageDialog> createState() => _EditMessageDialogState();
}

class _EditMessageDialogState extends State<_EditMessageDialog> {
  late final TextEditingController _controller;

  @override
  void initState() {
    super.initState();
    _controller = TextEditingController(text: widget.initialBody);
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Chỉnh sửa tin nhắn'),
      content: TextField(
        controller: _controller,
        maxLines: 3,
        decoration: const InputDecoration(border: OutlineInputBorder()),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Hủy'),
        ),
        FilledButton(
          onPressed: () => Navigator.of(context).pop(_controller.text),
          child: const Text('Lưu'),
        ),
      ],
    );
  }
}
