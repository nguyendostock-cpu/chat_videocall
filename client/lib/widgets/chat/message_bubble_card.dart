import 'dart:async';
import 'dart:math' as math;

import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/message_context_menu.dart';
import 'package:chat_client/widgets/chat/message_hover_toolbar.dart';
import 'package:flutter/material.dart';

/// Interactive chat message bubble supporting desktop hover toolbar, right-click menu,
/// and mobile long-press sheet.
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
    this.isFirstInGroup = true,
    this.isLastInGroup = true,
    this.senderName,
    this.onReportMessage,
    this.onCopyMessage,
    super.key,
  });

  final MessageDto message;
  final bool isMine;
  final MemberRoleDto? myRole;
  final bool isHighlighted;
  final bool isMediaExpired;
  final bool isFirstInGroup;
  final bool isLastInGroup;
  final String? senderName;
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

  BorderRadius _bubbleBorderRadius() {
    const outer = Radius.circular(18);
    const grouped = Radius.circular(6);
    const tail = Radius.circular(4);
    if (widget.isMine) {
      return BorderRadius.only(
        topLeft: outer,
        bottomLeft: outer,
        topRight: widget.isFirstInGroup ? outer : grouped,
        bottomRight: widget.isLastInGroup ? tail : grouped,
      );
    }
    return BorderRadius.only(
      topRight: outer,
      bottomRight: outer,
      topLeft: widget.isFirstInGroup ? outer : grouped,
      bottomLeft: widget.isLastInGroup ? tail : grouped,
    );
  }

  String _resolveAttachmentLabel(MediaMetadataDto? media) {
    final name = media?.fileName.trim() ?? '';
    if (name.isNotEmpty && !looksLikeRawUuid(name)) {
      return name;
    }
    return 'Tệp đính kèm';
  }

  @override
  Widget build(BuildContext context) {
    final msg = widget.message;
    final isRevoked = msg.revokedAtMs != null;
    final mediaId = msg.mediaId ?? msg.media?.mediaId;
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final screenWidth = MediaQuery.sizeOf(context).width;
    final maxBubbleWidth = screenWidth >= AppBreakpoints.mediumMinWidth
        ? math.min(520.0, screenWidth * 0.62)
        : math.min(340.0, screenWidth * 0.78);

    final bubbleColor = widget.isHighlighted
        ? colors.tertiaryContainer
        : widget.isMine
            ? colors.primaryContainer
            : colors.surfaceContainerHigh;
    final textColor = widget.isHighlighted
        ? colors.onTertiaryContainer
        : widget.isMine
            ? colors.onPrimaryContainer
            : colors.onSurface;
    final radius = _bubbleBorderRadius();

    final actions = buildMessageActionItems(
      message: msg,
      isMine: widget.isMine,
      myRole: widget.myRole,
    );

    final bubble = ConstrainedBox(
      constraints: BoxConstraints(maxWidth: maxBubbleWidth),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: bubbleColor,
          borderRadius: radius,
          border: widget.isHighlighted ? Border.all(color: colors.tertiary, width: 1.5) : null,
        ),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(12, 8, 12, 6),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              if (!widget.isMine &&
                  widget.isFirstInGroup &&
                  widget.senderName != null &&
                  widget.senderName!.isNotEmpty) ...<Widget>[
                Text(
                  widget.senderName!,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.labelMedium?.copyWith(
                    color: colors.primary,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 2),
              ],
              if (isRevoked)
                Text(
                  'Tin nhắn đã được thu hồi',
                  style: theme.textTheme.bodyMedium?.copyWith(
                    fontStyle: FontStyle.italic,
                    color: textColor.withValues(alpha: 0.72),
                  ),
                )
              else ...<Widget>[
                if (mediaId != null) _buildMediaAttachment(context, textColor),
                if (msg.bodyText != null && msg.bodyText!.isNotEmpty)
                  Text(
                    msg.bodyText!,
                    style: theme.textTheme.bodyMedium?.copyWith(color: textColor, height: 1.35),
                  ),
              ],
              const SizedBox(height: AppSpacing.xs),
              _MessageMetaRow(
                message: msg,
                isMine: widget.isMine,
                isRevoked: isRevoked,
                metaColor: textColor.withValues(alpha: 0.68),
                onRetryOutbox: widget.onRetryOutbox,
              ),
            ],
          ),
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

  Widget _buildMediaAttachment(BuildContext context, Color textColor) {
    final media = widget.message.media;
    final isImage = media?.mimeType.startsWith('image/') ?? false;
    final label = widget.isMediaExpired
        ? L10nKeys.resolve(L10nKeys.errorMediaExpired)
        : _resolveAttachmentLabel(media);
    final sizeLabel = (!widget.isMediaExpired && media != null && media.sizeBytes > 0)
        ? formatFileSize(media.sizeBytes)
        : null;

    return Padding(
      padding: const EdgeInsets.only(bottom: 6),
      child: Material(
        color: textColor.withValues(alpha: 0.08),
        borderRadius: BorderRadius.circular(AppRadii.md),
        child: InkWell(
          borderRadius: BorderRadius.circular(AppRadii.md),
          onTap: () => widget.onOpenMedia(widget.message),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Icon(
                  isImage ? Icons.image_outlined : Icons.insert_drive_file_outlined,
                  size: 20,
                  color: textColor,
                ),
                const SizedBox(width: AppSpacing.sm),
                Flexible(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Text(
                        label,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                              color: textColor,
                              fontWeight: FontWeight.w500,
                            ),
                      ),
                      if (sizeLabel != null)
                        Text(
                          sizeLabel,
                          style: Theme.of(context).textTheme.labelSmall?.copyWith(
                            color: textColor.withValues(alpha: 0.72),
                            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                          ),
                        ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _MessageMetaRow extends StatelessWidget {
  const _MessageMetaRow({
    required this.message,
    required this.isMine,
    required this.isRevoked,
    required this.metaColor,
    required this.onRetryOutbox,
  });

  final MessageDto message;
  final bool isMine;
  final bool isRevoked;
  final Color metaColor;
  final ValueChanged<String> onRetryOutbox;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final metaStyle = Theme.of(context).textTheme.labelSmall?.copyWith(
      color: metaColor,
      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    );
    final isFailed = message.sendStatus.startsWith('FAILED');
    final isRetryableFailure = message.sendStatus == 'FAILED';
    final isSending = message.sendStatus == 'SENDING';
    final isSent = message.sendStatus == 'SENT';
    final clockTime = formatMessageClockTime(message.createdAtMs);

    return Wrap(
      alignment: WrapAlignment.end,
      crossAxisAlignment: WrapCrossAlignment.center,
      spacing: 6,
      runSpacing: 2,
      children: <Widget>[
        if (!isRevoked && message.editedAtMs != null) Text('(đã chỉnh sửa)', style: metaStyle),
        if (clockTime.isNotEmpty) Text(clockTime, style: metaStyle),
        if (isMine && isSending)
          Tooltip(
            message: 'Đang gửi...',
            child: Icon(Icons.schedule, size: 13, color: metaColor),
          ),
        if (isMine && isSent)
          Tooltip(
            message: 'Đã gửi',
            child: Icon(Icons.done, size: 14, color: metaColor),
          ),
        if (isFailed) ...<Widget>[
          Icon(Icons.error_outline, size: 14, color: colors.error),
          Text('Gửi thất bại', style: metaStyle?.copyWith(color: colors.error)),
          if (isRetryableFailure && message.clientMsgId != null)
            TextButton(
              style: TextButton.styleFrom(
                visualDensity: VisualDensity.compact,
                padding: const EdgeInsets.symmetric(horizontal: 6),
                minimumSize: const Size(0, 24),
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              ),
              onPressed: () => onRetryOutbox(message.clientMsgId!),
              child: const Text('Thử lại'),
            ),
        ],
      ],
    );
  }
}
