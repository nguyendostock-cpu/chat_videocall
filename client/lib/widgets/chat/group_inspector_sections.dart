import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Top summary header and admin action buttons inside `GroupInspectorPanel`.
class GroupInspectorHeaderSection extends StatelessWidget {
  const GroupInspectorHeaderSection({
    required this.detail,
    required this.canManage,
    required this.isOffline,
    required this.onEditGroup,
    required this.onAddMembers,
    required this.onCreateInvite,
    super.key,
  });

  final ConversationDetailDto detail;
  final bool canManage;
  final bool isOffline;
  final VoidCallback onEditGroup;
  final VoidCallback onAddMembers;
  final VoidCallback onCreateInvite;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            CircleAvatar(
              radius: 22,
              child: Icon(detail.summary.isGroup ? Icons.group : Icons.person),
            ),
            const SizedBox(width: AppSpacing.md),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    detail.summary.title,
                    style: Theme.of(context).textTheme.titleMedium,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                  ),
                  Text(
                    '${detail.members.length} thành viên',
                    style: Theme.of(context).textTheme.bodySmall?.copyWith(
                      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                    ),
                  ),
                ],
              ),
            ),
            if (canManage)
              IconButton(
                tooltip: isOffline ? 'Cần kết nối mạng' : 'Sửa thông tin nhóm',
                onPressed: isOffline ? null : onEditGroup,
                icon: const Icon(Icons.edit_outlined, size: 18),
              ),
          ],
        ),
        if (canManage) ...<Widget>[
          const SizedBox(height: AppSpacing.md),
          Wrap(
            spacing: AppSpacing.sm,
            runSpacing: AppSpacing.sm,
            children: <Widget>[
              FilledButton.tonalIcon(
                onPressed: isOffline ? null : onAddMembers,
                icon: const Icon(Icons.person_add, size: 18),
                label: const Text('Thêm'),
              ),
              OutlinedButton.icon(
                onPressed: isOffline ? null : onCreateInvite,
                icon: const Icon(Icons.link, size: 18),
                label: const Text('Mã mời'),
              ),
            ],
          ),
        ],
      ],
    );
  }
}

/// RBAC member list section rendered inside `GroupInspectorPanel`.
class GroupInspectorMembersSection extends StatelessWidget {
  const GroupInspectorMembersSection({
    required this.members,
    required this.currentUserId,
    required this.canManage,
    required this.isOwner,
    required this.isOffline,
    required this.onMemberAction,
    super.key,
  });

  final List<ConversationMemberDto> members;
  final String? currentUserId;
  final bool canManage;
  final bool isOwner;
  final bool isOffline;
  final void Function(String userId, String action) onMemberAction;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Text(
          'Thành viên (${members.length})',
          style: Theme.of(context).textTheme.titleSmall?.copyWith(
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
        const SizedBox(height: AppSpacing.sm),
        for (final member in members)
          ListTile(
            dense: true,
            contentPadding: EdgeInsets.zero,
            title: Text(member.displayName, maxLines: 1, overflow: TextOverflow.ellipsis),
            subtitle: Text('@${member.username} • ${member.role.name.toUpperCase()}'),
            trailing: (canManage && !isOffline && member.userId != currentUserId)
                ? PopupMenuButton<String>(
                    iconSize: 18,
                    onSelected: (action) => onMemberAction(member.userId, action),
                    itemBuilder: (_) => <PopupMenuEntry<String>>[
                      if (isOwner) ...<PopupMenuEntry<String>>[
                        const PopupMenuItem<String>(
                          value: 'owner',
                          child: Text('Chuyển quyền OWNER'),
                        ),
                        const PopupMenuItem<String>(
                          value: 'admin',
                          child: Text('Đặt làm ADMIN'),
                        ),
                        const PopupMenuItem<String>(
                          value: 'member',
                          child: Text('Đặt làm MEMBER'),
                        ),
                      ],
                      const PopupMenuItem<String>(
                        value: 'remove',
                        child: Text('Xóa khỏi nhóm'),
                      ),
                    ],
                  )
                : null,
          ),
      ],
    );
  }
}

/// Recent media and file list rendered inside `GroupInspectorPanel`.
class GroupInspectorMediaSection extends StatelessWidget {
  const GroupInspectorMediaSection({
    required this.mediaItems,
    super.key,
  });

  final List<MessageDto> mediaItems;

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Text('Media & tệp gần đây', style: Theme.of(context).textTheme.titleSmall),
        const SizedBox(height: AppSpacing.sm),
        if (mediaItems.isEmpty)
          Text(
            'Chưa có ảnh hoặc tệp nào trong nhóm',
            style: Theme.of(context).textTheme.bodySmall,
          )
        else
          for (final item in mediaItems.take(8))
            ListTile(
              dense: true,
              contentPadding: EdgeInsets.zero,
              leading: const Icon(Icons.insert_drive_file_outlined, size: 18),
              title: Text(
                item.media?.fileName ?? (item.mediaId ?? 'Tệp'),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              subtitle: item.media != null
                  ? Text(
                      _formatBytes(item.media!.sizeBytes),
                      style: const TextStyle(
                        fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
                      ),
                    )
                  : null,
            ),
      ],
    );
  }

  String _formatBytes(int bytes) {
    if (bytes < 1024) return '$bytes B';
    if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(1)} KB';
    return '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';
  }
}

/// Error state view for `GroupInspectorPanel` with Retry and Close actions.
class GroupInspectorErrorView extends StatelessWidget {
  const GroupInspectorErrorView({
    required this.message,
    required this.onRetry,
    required this.onClose,
    super.key,
  });

  final String message;
  final VoidCallback onRetry;
  final VoidCallback onClose;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.lg),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Text(message, textAlign: TextAlign.center),
            const SizedBox(height: AppSpacing.md),
            Wrap(
              spacing: AppSpacing.sm,
              children: <Widget>[
                FilledButton(onPressed: onRetry, child: const Text('Thử lại')),
                OutlinedButton(onPressed: onClose, child: const Text('Đóng ngăn')),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
