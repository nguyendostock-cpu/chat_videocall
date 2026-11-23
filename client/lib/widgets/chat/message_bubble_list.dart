import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/widgets/call/call_event_bubble.dart';
import 'package:flutter/material.dart';

/// Renders the scrollable chat timeline including system events, gap markers, and bubbles.
class MessageBubbleList extends StatelessWidget {
  const MessageBubbleList({
    required this.messages,
    required this.currentUserId,
    required this.highlightedRowId,
    required this.mediaExpiredIds,
    required this.hasMoreOlder,
    required this.isLoadingMore,
    required this.onLoadOlder,
    required this.onRetryOutbox,
    required this.onEditMessage,
    required this.onRevokeMessage,
    required this.onOpenMedia,
    super.key,
  });

  final List<MessageDto> messages;
  final String? currentUserId;
  final int? highlightedRowId;
  final Set<String> mediaExpiredIds;
  final bool hasMoreOlder;
  final bool isLoadingMore;
  final VoidCallback onLoadOlder;
  final ValueChanged<String> onRetryOutbox;
  final ValueChanged<MessageDto> onEditMessage;
  final ValueChanged<String> onRevokeMessage;
  final ValueChanged<MessageDto> onOpenMedia;

  @override
  Widget build(BuildContext context) {
    if (messages.isEmpty) {
      return const Center(child: Text('Chưa có tin nhắn nào.'));
    }

    return ListView.builder(
      padding: const EdgeInsets.all(12),
      itemCount: messages.length + (hasMoreOlder ? 1 : 0),
      itemBuilder: (context, index) {
        if (hasMoreOlder && index == 0) {
          return Center(
            child: TextButton(
              onPressed: isLoadingMore ? null : onLoadOlder,
              child: Text(isLoadingMore ? 'Đang tải...' : 'Tải tin nhắn cũ hơn'),
            ),
          );
        }
        final msgIndex = hasMoreOlder ? index - 1 : index;
        final msg = messages[msgIndex];
        return _buildMessageItem(msg);
      },
    );
  }

  Widget _buildMessageItem(MessageDto msg) {
    if (msg.markerKind != null) {
      final markerText = msg.markerKind == TimelineMarkerKind.syncGapExpired
          ? L10nKeys.resolve(L10nKeys.infoSyncGapExpired)
          : L10nKeys.resolve(L10nKeys.infoSyncEpochReset);
      return _TimelineChip(text: markerText, verticalPadding: 8);
    }

    if (msg.msgType == MessageTypeDto.systemGroup || msg.systemEvent != null) {
      final text = msg.systemEvent != null
          ? _formatSystemEvent(msg.systemEvent!)
          : (msg.bodyText ?? 'Sự kiện nhóm');
      return _TimelineChip(text: text, verticalPadding: 6);
    }

    if (msg.msgType == MessageTypeDto.callEvent) {
      return CallEventBubble(rawBody: msg.bodyText);
    }

    final mediaId = msg.mediaId ?? msg.media?.mediaId;
    return _MessageBubbleCard(
      message: msg,
      isMine: currentUserId != null && msg.senderId == currentUserId,
      isHighlighted: highlightedRowId == msg.localRowId,
      isMediaExpired: mediaId != null && mediaExpiredIds.contains(mediaId),
      onRetryOutbox: onRetryOutbox,
      onEditMessage: onEditMessage,
      onRevokeMessage: onRevokeMessage,
      onOpenMedia: onOpenMedia,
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
}

class _TimelineChip extends StatelessWidget {
  const _TimelineChip({
    required this.text,
    required this.verticalPadding,
  });

  final String text;
  final double verticalPadding;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: EdgeInsets.symmetric(vertical: verticalPadding),
      child: Center(
        child: Chip(label: Text(text, textAlign: TextAlign.center)),
      ),
    );
  }
}

class _MessageBubbleCard extends StatelessWidget {
  const _MessageBubbleCard({
    required this.message,
    required this.isMine,
    required this.isHighlighted,
    required this.isMediaExpired,
    required this.onRetryOutbox,
    required this.onEditMessage,
    required this.onRevokeMessage,
    required this.onOpenMedia,
  });

  final MessageDto message;
  final bool isMine;
  final bool isHighlighted;
  final bool isMediaExpired;
  final ValueChanged<String> onRetryOutbox;
  final ValueChanged<MessageDto> onEditMessage;
  final ValueChanged<String> onRevokeMessage;
  final ValueChanged<MessageDto> onOpenMedia;

  @override
  Widget build(BuildContext context) {
    final isRevoked = message.revokedAtMs != null;
    final mediaId = message.mediaId ?? message.media?.mediaId;
    final colors = Theme.of(context).colorScheme;
    final cardColor = isHighlighted
        ? colors.tertiaryContainer
        : isMine
            ? colors.primaryContainer
            : colors.surfaceContainerHighest;

    return Align(
      alignment: isMine ? Alignment.centerRight : Alignment.centerLeft,
      child: Card(
        color: cardColor,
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
                if (mediaId != null) _buildMediaAttachment(mediaId),
                if (message.bodyText != null && message.bodyText!.isNotEmpty)
                  Text(message.bodyText!),
                if (message.editedAtMs != null)
                  Text(
                    '(đã chỉnh sửa)',
                    style: Theme.of(context).textTheme.labelSmall,
                  ),
              ],
              const SizedBox(height: 4),
              _MessageStatusRow(
                message: message,
                isMine: isMine,
                isRevoked: isRevoked,
                onRetryOutbox: onRetryOutbox,
                onEditMessage: onEditMessage,
                onRevokeMessage: onRevokeMessage,
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildMediaAttachment(String mediaId) {
    return InkWell(
      onTap: () => onOpenMedia(message),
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
                    : (message.media?.fileName ?? 'Tệp: $mediaId'),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _MessageStatusRow extends StatelessWidget {
  const _MessageStatusRow({
    required this.message,
    required this.isMine,
    required this.isRevoked,
    required this.onRetryOutbox,
    required this.onEditMessage,
    required this.onRevokeMessage,
  });

  final MessageDto message;
  final bool isMine;
  final bool isRevoked;
  final ValueChanged<String> onRetryOutbox;
  final ValueChanged<MessageDto> onEditMessage;
  final ValueChanged<String> onRevokeMessage;

  @override
  Widget build(BuildContext context) {
    final isFailed = message.sendStatus.startsWith('FAILED');
    final isRetryableFailure = message.sendStatus == 'FAILED';
    final isSending = message.sendStatus == 'SENDING';

    return Row(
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
          if (isRetryableFailure && message.clientMsgId != null)
            TextButton(
              onPressed: () => onRetryOutbox(message.clientMsgId!),
              child: const Text('Thử lại'),
            ),
        ],
        if (!isRevoked && message.serverMsgId != null && isMine)
          PopupMenuButton<String>(
            iconSize: 16,
            onSelected: (action) {
              if (action == 'edit') {
                onEditMessage(message);
              } else if (action == 'revoke') {
                onRevokeMessage(message.serverMsgId!);
              }
            },
            itemBuilder: (_) => const <PopupMenuEntry<String>>[
              PopupMenuItem<String>(value: 'edit', child: Text('Chỉnh sửa')),
              PopupMenuItem<String>(value: 'revoke', child: Text('Thu hồi')),
            ],
          ),
      ],
    );
  }
}
