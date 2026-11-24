import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/call/call_event_bubble.dart';
import 'package:chat_client/widgets/chat/message_bubble_card.dart';
import 'package:chat_client/widgets/e2ee/e2ee_desync_message_card.dart';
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
    this.currentUserRole,
    this.onReportMessage,
    this.onCopyMessage,
    this.desyncMessageIds = const <String>{},
    this.resyncingMessageIds = const <String>{},
    this.onRetryDesync,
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
  final MemberRoleDto? currentUserRole;
  final ValueChanged<MessageDto>? onReportMessage;
  final ValueChanged<MessageDto>? onCopyMessage;
  final Set<String> desyncMessageIds;
  final Set<String> resyncingMessageIds;
  final ValueChanged<String>? onRetryDesync;

  @override
  Widget build(BuildContext context) {
    if (messages.isEmpty) {
      return const Center(
        child: Padding(
          padding: EdgeInsets.all(AppSpacing.lg),
          child: Text('Chưa có tin nhắn nào. Hãy gửi lời chào đầu tiên.'),
        ),
      );
    }

    return AdaptiveScrollbar(
      builder: (context, scrollController) => ListView.builder(
        controller: scrollController,
        physics: AppBreakpoints.scrollPhysicsFor(context),
        padding: const EdgeInsets.all(AppSpacing.md),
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
          return _buildMessageItem(messages[msgIndex]);
        },
      ),
    );
  }

  Widget _buildMessageItem(MessageDto msg) {
    if (msg.markerKind != null) {
      final markerText = msg.markerKind == TimelineMarkerKind.syncGapExpired
          ? L10nKeys.resolve(L10nKeys.infoSyncGapExpired)
          : L10nKeys.resolve(L10nKeys.infoSyncEpochReset);
      return _TimelineChip(text: markerText, verticalPadding: AppSpacing.sm);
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

    final desyncKey = msg.serverMsgId ?? msg.clientMsgId ?? '${msg.localRowId}';
    final isDesync = msg.sendStatus == 'E2EE_DESYNC' ||
        msg.sendStatus == 'DECRYPTION_DESYNC' ||
        (msg.serverMsgId != null && desyncMessageIds.contains(msg.serverMsgId)) ||
        (msg.clientMsgId != null && desyncMessageIds.contains(msg.clientMsgId)) ||
        desyncMessageIds.contains('${msg.localRowId}');
    if (isDesync) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: AppSpacing.xs),
        child: E2eeDesyncMessageCard(
          isMine: currentUserId != null && msg.senderId == currentUserId,
          isRetrying: resyncingMessageIds.contains(desyncKey),
          onRetrySync: () => onRetryDesync?.call(desyncKey),
        ),
      );
    }

    final mediaId = msg.mediaId ?? msg.media?.mediaId;
    return MessageBubbleCard(
      message: msg,
      isMine: currentUserId != null && msg.senderId == currentUserId,
      myRole: currentUserRole,
      isHighlighted: highlightedRowId == msg.localRowId,
      isMediaExpired: mediaId != null && mediaExpiredIds.contains(mediaId),
      onRetryOutbox: onRetryOutbox,
      onEditMessage: onEditMessage,
      onRevokeMessage: onRevokeMessage,
      onOpenMedia: onOpenMedia,
      onReportMessage: onReportMessage,
      onCopyMessage: onCopyMessage,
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
