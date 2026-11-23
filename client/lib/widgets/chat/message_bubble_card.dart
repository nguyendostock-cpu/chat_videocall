import 'dart:async';

import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/message_context_menu.dart';
import 'package:chat_client/widgets/chat/message_hover_toolbar.dart';
import 'package:flutter/material.dart';

/// Interactive chat message card supporting desktop hover toolbar, right-click menu, and long-press sheet.
class MessageBubbleCard extends StatefulWidget {
  const MessageBubbleCard({
    required this.message,
    required this.isMine,
    required this.myRole,
    required this.isHighlighted,
    required this.isMediaExpired,
    required this.onRetryOutbox,
    required this.onEditMessage,
    required this.onRevokeMessage,
    required this.onOpenMedia,
    this.onReportMessage,
    this.onCopyMessage,
    super.key,
  });

  final MessageDto message;
  final bool isMine;
  final MemberRoleDto? myRole;
  final bool isHighlighted;
  final bool isMediaExpired;
  final ValueChanged<String> onRetryOutbox;
  final ValueChanged<MessageDto> onEditMessage;
  final ValueChanged<String> onRevokeMessage;
  final ValueChanged<MessageDto> onOpenMedia;
  final ValueChanged<MessageDto>? onReportMessage;
  final ValueChanged<MessageDto>? onCopyMessage;

  @override
  State<MessageBubbleCard> createState() => _MessageBubbleCardState();
}

class _MessageBubbleCardState extends State<MessageBubbleCard> {
  bool _isHovered = false;

  @override
  Widget build(BuildContext context) {
    final msg = widget.message;
    final isRevoked = msg.revokedAtMs != null;
    final mediaId = msg.mediaId ?? msg.media?.mediaId;
    final colors = Theme.of(context).colorScheme;
    final cardColor = widget.isHighlighted
        ? colors.tertiaryContainer
        : widget.isMine
            ? colors.primaryContainer
            : colors.surfaceContainerHighest;

    final actions = buildMessageActionItems(
      message: msg,
      isMine: widget.isMine,
      myRole: widget.myRole,
    );

    final bubble = Card(
      color: cardColor,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(AppRadii.lg),
      ),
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
              if (msg.bodyText != null && msg.bodyText!.isNotEmpty) Text(msg.bodyText!),
              if (msg.editedAtMs != null)
                Text(
                  '(đã chỉnh sửa)',
                  style: Theme.of(context).textTheme.labelSmall,
                ),
            ],
            const SizedBox(height: AppSpacing.xs),
            _MessageStatusRow(
              message: msg,
              actions: actions,
              onRetryOutbox: widget.onRetryOutbox,
              onActionSelected: (action) => _handleAction(context, action),
            ),
          ],
        ),
      ),
    );

    return MouseRegion(
      onEnter: (_) => setState(() => _isHovered = true),
      onExit: (_) => setState(() => _isHovered = false),
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onSecondaryTapUp: actions.isEmpty
            ? null
            : (details) => unawaited(_openMenu(context, details.globalPosition)),
        onLongPress: actions.isEmpty ? null : () => unawaited(_openMenu(context, null)),
        child: Align(
          alignment: widget.isMine ? Alignment.centerRight : Alignment.centerLeft,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              if (widget.isMine && _isHovered && actions.isNotEmpty) ...<Widget>[
                MessageHoverToolbar(
                  actions: actions,
                  onActionSelected: (action) => _handleAction(context, action),
                ),
                const SizedBox(width: AppSpacing.xs),
              ],
              Flexible(child: bubble),
              if (!widget.isMine && _isHovered && actions.isNotEmpty) ...<Widget>[
                const SizedBox(width: AppSpacing.xs),
                MessageHoverToolbar(
                  actions: actions,
                  onActionSelected: (action) => _handleAction(context, action),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _openMenu(BuildContext context, Offset? globalPosition) {
    return showMessageContextMenu(
      context: context,
      message: widget.message,
      isMine: widget.isMine,
      myRole: widget.myRole,
      onEditMessage: widget.onEditMessage,
      onRevokeMessage: widget.onRevokeMessage,
      onReportMessage: widget.onReportMessage,
      onCopyMessage: widget.onCopyMessage,
      globalPosition: globalPosition,
    );
  }

  void _handleAction(BuildContext context, MessageMenuAction action) {
    unawaited(
      dispatchMessageMenuAction(
        context: context,
        action: action,
        message: widget.message,
        onEditMessage: widget.onEditMessage,
        onRevokeMessage: widget.onRevokeMessage,
        onReportMessage: widget.onReportMessage,
        onCopyMessage: widget.onCopyMessage,
      ),
    );
  }

  Widget _buildMediaAttachment(String mediaId) {
    return InkWell(
      onTap: () => widget.onOpenMedia(widget.message),
      child: Padding(
        padding: const EdgeInsets.only(bottom: 6),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            const Icon(Icons.insert_drive_file, size: 18),
            const SizedBox(width: 6),
            Flexible(
              child: Text(
                widget.isMediaExpired
                    ? L10nKeys.resolve(L10nKeys.errorMediaExpired)
                    : (widget.message.media?.fileName ?? 'Tệp: $mediaId'),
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
    required this.actions,
    required this.onRetryOutbox,
    required this.onActionSelected,
  });

  final MessageDto message;
  final List<AdaptiveActionItem> actions;
  final ValueChanged<String> onRetryOutbox;
  final ValueChanged<MessageMenuAction> onActionSelected;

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
        if (actions.isNotEmpty)
          PopupMenuButton<String>(
            tooltip: 'Tùy chọn tin nhắn',
            iconSize: 16,
            onSelected: (selectedId) {
              final action = MessageMenuAction.values.firstWhere(
                (value) => value.name == selectedId,
                orElse: () => MessageMenuAction.copy,
              );
              onActionSelected(action);
            },
            itemBuilder: (_) => <PopupMenuEntry<String>>[
              for (final item in actions) ...<PopupMenuEntry<String>>[
                if (item.showDividerBefore) const PopupMenuDivider(),
                PopupMenuItem<String>(
                  value: item.id,
                  child: Text(item.label),
                ),
              ],
            ],
          ),
      ],
    );
  }
}
