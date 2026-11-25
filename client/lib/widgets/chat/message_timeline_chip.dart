import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Centered tonal pill chip used for date separators, sync markers, and group events.
class MessageTimelineChip extends StatelessWidget {
  const MessageTimelineChip({
    required this.text,
    required this.verticalPadding,
    super.key,
  });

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
              style: Theme.of(context).textTheme.labelSmall?.copyWith(
                    color: colors.onSurfaceVariant,
                  ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Formats a [ConversationEventDto] into a clean Vietnamese timeline message without raw UUIDs.
String formatConversationSystemEvent(
  ConversationEventDto event,
  String? Function(String userId) resolveMemberDisplayName,
) {
  final targetId = event.targetUserId.trim();
  final targetName = resolveMemberDisplayName(targetId) ??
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
