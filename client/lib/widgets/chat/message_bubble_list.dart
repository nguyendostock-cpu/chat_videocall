import 'dart:async';

import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/call/call_event_bubble.dart';
import 'package:chat_client/widgets/chat/message_bubble_card.dart';
import 'package:chat_client/widgets/e2ee/e2ee_desync_message_card.dart';
import 'package:flutter/material.dart';

const int _kMessageGroupWindowMs = 3 * 60 * 1000;
const double _kScrollToBottomThreshold = 180.0;

/// Renders the scrollable chat timeline with date separators, grouped bubbles, and system chips.
class MessageBubbleList extends StatefulWidget {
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
    this.isGroup = false,
    this.anchorRowId,
    this.memberNamesById = const <String, String>{},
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
  final bool isGroup;
  final int? anchorRowId;
  final Map<String, String> memberNamesById;
  final MemberRoleDto? currentUserRole;
  final ValueChanged<MessageDto>? onReportMessage;
  final ValueChanged<MessageDto>? onCopyMessage;
  final Set<String> desyncMessageIds;
  final Set<String> resyncingMessageIds;
  final ValueChanged<String>? onRetryDesync;

  @override
  State<MessageBubbleList> createState() => _MessageBubbleListState();
}

class _MessageBubbleListState extends State<MessageBubbleList> {
  final ScrollController _scrollController = ScrollController();
  bool _showScrollToBottom = false;
  bool _initialScrollDone = false;

  @override
  void initState() {
    super.initState();
    _scrollController.addListener(_handleScrollChange);
    if (widget.anchorRowId == null && widget.messages.isNotEmpty) {
      _initialScrollDone = true;
      _scheduleScrollToBottom(animate: false);
    }
  }

  @override
  void didUpdateWidget(covariant MessageBubbleList oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.messages.isEmpty) return;
    if (!_initialScrollDone && widget.anchorRowId == null) {
      _initialScrollDone = true;
      _scheduleScrollToBottom(animate: false);
      return;
    }
    final oldLastId = oldWidget.messages.isEmpty ? null : oldWidget.messages.last.localRowId;
    final newLast = widget.messages.last;
    if (oldLastId != newLast.localRowId) {
      final isMine = widget.currentUserId != null && newLast.senderId == widget.currentUserId;
      if (isMine || !_showScrollToBottom) {
        _scheduleScrollToBottom(animate: true);
      }
    }
  }

  @override
  void dispose() {
    _scrollController
      ..removeListener(_handleScrollChange)
      ..dispose();
    super.dispose();
  }

  void _handleScrollChange() {
    if (!_scrollController.hasClients) return;
    final distance = _scrollController.position.maxScrollExtent - _scrollController.offset;
    final shouldShow = distance > _kScrollToBottomThreshold;
    if (shouldShow != _showScrollToBottom) setState(() => _showScrollToBottom = shouldShow);
  }

  void _scheduleScrollToBottom({required bool animate}) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_scrollController.hasClients) return;
      final target = _scrollController.position.maxScrollExtent;
      if (target <= 0) return;
      final duration = animate ? AppDurations.resolve(context, AppDurations.fast) : Duration.zero;
      if (duration == Duration.zero) {
        _scrollController.jumpTo(target);
      } else {
        unawaited(
          _scrollController.animateTo(target, duration: duration, curve: AppDurations.curve),
        );
      }
    });
  }

  bool _isDesync(MessageDto msg) {
    return msg.sendStatus == 'E2EE_DESYNC' ||
        msg.sendStatus == 'DECRYPTION_DESYNC' ||
        (msg.serverMsgId != null && widget.desyncMessageIds.contains(msg.serverMsgId)) ||
        (msg.clientMsgId != null && widget.desyncMessageIds.contains(msg.clientMsgId)) ||
        widget.desyncMessageIds.contains('${msg.localRowId}');
  }

  bool _isRegularBubble(MessageDto msg) {
    return msg.markerKind == null &&
        msg.msgType != MessageTypeDto.systemGroup &&
        msg.systemEvent == null &&
        msg.msgType != MessageTypeDto.callEvent &&
        !_isDesync(msg);
  }

  bool _belongsToSameCluster(MessageDto a, MessageDto b) {
    if (!_isRegularBubble(a) || !_isRegularBubble(b) || a.senderId != b.senderId) return false;
    if (a.createdAtMs > 0 &&
        b.createdAtMs > 0 &&
        !isSameCalendarDay(a.createdAtMs, b.createdAtMs)) {
      return false;
    }
    return (b.createdAtMs - a.createdAtMs).abs() <= _kMessageGroupWindowMs;
  }

  String? _resolveMemberDisplayName(String userId) {
    final mapped = widget.memberNamesById[userId]?.trim();
    return mapped != null && mapped.isNotEmpty && !looksLikeRawUuid(mapped) ? mapped : null;
  }

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    if (widget.messages.isEmpty) {
      return ColoredBox(
        color: colors.surfaceContainerLowest,
        child: const Center(
          child: Padding(
            padding: EdgeInsets.all(AppSpacing.lg),
            child: Text('Chưa có tin nhắn nào. Hãy gửi lời chào đầu tiên.'),
          ),
        ),
      );
    }

    return ColoredBox(
      color: colors.surfaceContainerLowest,
      child: Stack(
        children: <Widget>[
          AdaptiveScrollbar(
            controller: _scrollController,
            builder: (context, scrollController) => ListView.builder(
              controller: scrollController,
              physics: AppBreakpoints.scrollPhysicsFor(context),
              padding: const EdgeInsets.symmetric(
                horizontal: AppSpacing.md,
                vertical: AppSpacing.sm,
              ),
              itemCount: widget.messages.length + (widget.hasMoreOlder ? 1 : 0),
              itemBuilder: (context, index) {
                if (widget.hasMoreOlder && index == 0) {
                  return Center(
                    child: TextButton(
                      onPressed: widget.isLoadingMore ? null : widget.onLoadOlder,
                      child: Text(widget.isLoadingMore ? 'Đang tải...' : 'Tải tin nhắn cũ hơn'),
                    ),
                  );
                }
                return _buildMessageRow(widget.hasMoreOlder ? index - 1 : index);
              },
            ),
          ),
          if (_showScrollToBottom)
            Positioned(
              right: AppSpacing.lg,
              bottom: AppSpacing.lg,
              child: FilledButton.tonalIcon(
                style: FilledButton.styleFrom(shape: const StadiumBorder()),
                onPressed: () => _scheduleScrollToBottom(animate: true),
                icon: const Icon(Icons.keyboard_arrow_down, size: 18),
                label: const Text('Mới nhất'),
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildMessageRow(int msgIndex) {
    final msg = widget.messages[msgIndex];
    final prev = msgIndex > 0 ? widget.messages[msgIndex - 1] : null;
    final next = msgIndex + 1 < widget.messages.length ? widget.messages[msgIndex + 1] : null;
    final showDateChip = msg.createdAtMs > 0 &&
        (prev == null ||
            prev.createdAtMs <= 0 ||
            !isSameCalendarDay(prev.createdAtMs, msg.createdAtMs));
    final itemWidget = _buildMessageItem(
      msg,
      isFirstInGroup: prev == null || !_belongsToSameCluster(prev, msg),
      isLastInGroup: next == null || !_belongsToSameCluster(msg, next),
    );
    if (!showDateChip) return itemWidget;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _TimelineChip(text: formatDateSeparator(msg.createdAtMs), verticalPadding: AppSpacing.sm),
        itemWidget,
      ],
    );
  }

  Widget _buildMessageItem(
    MessageDto msg, {
    required bool isFirstInGroup,
    required bool isLastInGroup,
  }) {
    if (msg.markerKind != null) {
      final key = msg.markerKind == TimelineMarkerKind.syncGapExpired
          ? L10nKeys.infoSyncGapExpired
          : L10nKeys.infoSyncEpochReset;
      return _TimelineChip(text: L10nKeys.resolve(key), verticalPadding: AppSpacing.sm);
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
    if (_isDesync(msg)) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: AppSpacing.xs),
        child: E2eeDesyncMessageCard(
          isMine: widget.currentUserId != null && msg.senderId == widget.currentUserId,
          isRetrying: widget.resyncingMessageIds.contains(desyncKey),
          onRetrySync: () => widget.onRetryDesync?.call(desyncKey),
        ),
      );
    }

    final isMine = widget.currentUserId != null && msg.senderId == widget.currentUserId;
    final mediaId = msg.mediaId ?? msg.media?.mediaId;
    final senderName = widget.isGroup && !isMine ? _resolveMemberDisplayName(msg.senderId) : null;
    final card = MessageBubbleCard(
      message: msg,
      isMine: isMine,
      myRole: widget.currentUserRole,
      isHighlighted: widget.highlightedRowId == msg.localRowId,
      isMediaExpired: mediaId != null && widget.mediaExpiredIds.contains(mediaId),
      isFirstInGroup: isFirstInGroup,
      isLastInGroup: isLastInGroup,
      senderName: senderName,
      onRetryOutbox: widget.onRetryOutbox,
      onEditMessage: widget.onEditMessage,
      onRevokeMessage: widget.onRevokeMessage,
      onOpenMedia: widget.onOpenMedia,
      onReportMessage: widget.onReportMessage,
      onCopyMessage: widget.onCopyMessage,
    );

    final padding = EdgeInsets.only(
      top: isFirstInGroup ? AppSpacing.sm : 2.0,
      bottom: isLastInGroup ? AppSpacing.xs : 0.0,
    );
    if (!widget.isGroup || isMine) return Padding(padding: padding, child: card);

    return Padding(
      padding: padding,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          SizedBox(
            width: 30,
            child: isFirstInGroup
                ? Padding(
                    padding: const EdgeInsets.only(top: 2),
                    child: AppAvatar(
                      displayName: senderName ?? 'Thành viên',
                      seedId: msg.senderId,
                      radius: 14,
                    ),
                  )
                : null,
          ),
          const SizedBox(width: AppSpacing.xs),
          Expanded(child: card),
        ],
      ),
    );
  }

  String _formatSystemEvent(ConversationEventDto event) {
    final targetId = event.targetUserId.trim();
    final targetName = _resolveMemberDisplayName(targetId) ??
        (targetId.isNotEmpty && !looksLikeRawUuid(targetId) ? targetId : null);
    return switch (event.eventKind) {
      'CREATED' => 'Cuộc trò chuyện đã được tạo',
      'UPDATED' => event.newTitle != null && event.newTitle!.trim().isNotEmpty
          ? 'Tên nhóm đã đổi thành "${event.newTitle}"'
          : 'Thông tin nhóm đã được cập nhật',
      'MEMBER_ADDED' => targetName != null
          ? '$targetName đã được thêm vào nhóm'
          : 'Một thành viên đã được thêm vào nhóm',
      'MEMBER_REMOVED' =>
        targetName != null ? '$targetName đã rời nhóm' : 'Một thành viên đã rời nhóm',
      'ROLE_CHANGED' => targetName != null
          ? 'Vai trò của $targetName đổi thành ${event.newRole?.name ?? 'member'}'
          : 'Vai trò của một thành viên đã được cập nhật',
      _ => 'Sự kiện nhóm đã được cập nhật',
    };
  }
}

class _TimelineChip extends StatelessWidget {
  const _TimelineChip({required this.text, required this.verticalPadding});

  final String text;
  final double verticalPadding;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Padding(
      padding: EdgeInsets.symmetric(vertical: verticalPadding),
      child: Center(
        child: DecoratedBox(
          decoration: BoxDecoration(
            color: colors.surfaceContainerHigh,
            borderRadius: BorderRadius.circular(AppRadii.pill),
          ),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
            child: Text(
              text,
              textAlign: TextAlign.center,
              style: Theme.of(
                context,
              ).textTheme.labelSmall?.copyWith(color: colors.onSurfaceVariant),
            ),
          ),
        ),
      ),
    );
  }
}
