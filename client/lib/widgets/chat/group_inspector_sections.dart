import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Top summary header differentiating 1-1 Direct chats vs Group rooms with quick actions.
class GroupInspectorHeaderSection extends StatelessWidget {
  const GroupInspectorHeaderSection({
    required this.detail,
    required this.canManage,
    required this.isOffline,
    required this.onEditGroup,
    required this.onAddMembers,
    required this.onCreateInvite,
    this.currentUserId,
    this.onStartAudioCall,
    this.onStartVideoCall,
    this.onSearchInConversation,
    super.key,
  });

  final ConversationDetailDto detail;
  final String? currentUserId;
  final bool canManage;
  final bool isOffline;
  final VoidCallback onEditGroup;
  final VoidCallback onAddMembers;
  final VoidCallback onCreateInvite;
  final VoidCallback? onStartAudioCall;
  final VoidCallback? onStartVideoCall;
  final VoidCallback? onSearchInConversation;

  ConversationMemberDto? _findPeerMember() {
    for (final member in detail.members) {
      if (member.userId != currentUserId) return member;
    }
    return detail.members.isNotEmpty ? detail.members.first : null;
  }

  @override
  Widget build(BuildContext context) {
    final textTheme = Theme.of(context).textTheme;
    final isGroup = detail.summary.isGroup;
    final safeTitle = safeConversationTitle(title: detail.summary.title, isGroup: isGroup);
    final peer = isGroup ? null : _findPeerMember();
    final subtitleText = isGroup
        ? '${detail.members.length} thành viên'
        : (peer != null && peer.username.trim().isNotEmpty
            ? '@${peer.username}'
            : 'Trò chuyện trực tiếp 1-1');
    final hasDirectActions = !isGroup &&
        (onStartAudioCall != null || onStartVideoCall != null || onSearchInConversation != null);

    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.md),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Row(
              children: <Widget>[
                AppAvatar(
                  displayName: safeTitle,
                  seedId: detail.summary.id,
                  radius: 26,
                  isGroup: isGroup,
                ),
                const SizedBox(width: AppSpacing.md),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        safeTitle,
                        style: textTheme.titleMedium,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                      ),
                      const SizedBox(height: 2),
                      Text(
                        subtitleText,
                        style: textTheme.bodySmall?.copyWith(
                          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                        ),
                      ),
                    ],
                  ),
                ),
                if (isGroup && canManage)
                  IconButton(
                    tooltip: isOffline ? 'Cần kết nối mạng' : 'Sửa thông tin nhóm',
                    onPressed: isOffline ? null : onEditGroup,
                    icon: const Icon(Icons.edit_outlined, size: 18),
                  ),
              ],
            ),
            if (isGroup && canManage) ...<Widget>[
              const SizedBox(height: AppSpacing.md),
              Wrap(
                spacing: AppSpacing.sm,
                runSpacing: AppSpacing.sm,
                children: <Widget>[
                  FilledButton.tonalIcon(
                    onPressed: isOffline ? null : onAddMembers,
                    icon: const Icon(Icons.person_add, size: 18),
                    label: const Text('Thêm thành viên'),
                  ),
                  OutlinedButton.icon(
                    onPressed: isOffline ? null : onCreateInvite,
                    icon: const Icon(Icons.link, size: 18),
                    label: const Text('Tạo mã mời'),
                  ),
                ],
              ),
            ],
            if (hasDirectActions) ...<Widget>[
              const SizedBox(height: AppSpacing.md),
              Wrap(
                spacing: AppSpacing.sm,
                runSpacing: AppSpacing.sm,
                children: <Widget>[
                  if (onStartAudioCall != null)
                    FilledButton.tonalIcon(
                      onPressed: isOffline ? null : onStartAudioCall,
                      icon: const Icon(Icons.call, size: 18),
                      label: const Text('Gọi thoại'),
                    ),
                  if (onStartVideoCall != null)
                    FilledButton.tonalIcon(
                      onPressed: isOffline ? null : onStartVideoCall,
                      icon: const Icon(Icons.videocam_outlined, size: 18),
                      label: const Text('Gọi video'),
                    ),
                  if (onSearchInConversation != null)
                    OutlinedButton.icon(
                      onPressed: onSearchInConversation,
                      icon: const Icon(Icons.search, size: 18),
                      label: const Text('Tìm kiếm'),
                    ),
                ],
              ),
            ],
          ],
        ),
      ),
    );
  }
}

/// RBAC member list section rendered with [AppAvatar] and Vietnamese role badges.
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
        Card(
          margin: EdgeInsets.zero,
          clipBehavior: Clip.antiAlias,
          child: Column(
            children: <Widget>[
              for (var i = 0; i < members.length; i++) ...<Widget>[
                if (i > 0) const Divider(height: 1),
                _MemberRowTile(
                  member: members[i],
                  isSelf: members[i].userId == currentUserId,
                  canManage: canManage,
                  isOwner: isOwner,
                  isOffline: isOffline,
                  onAction: (action) => onMemberAction(members[i].userId, action),
                ),
              ],
            ],
          ),
        ),
      ],
    );
  }
}

class _MemberRowTile extends StatelessWidget {
  const _MemberRowTile({
    required this.member,
    required this.isSelf,
    required this.canManage,
    required this.isOwner,
    required this.isOffline,
    required this.onAction,
  });

  final ConversationMemberDto member;
  final bool isSelf;
  final bool canManage;
  final bool isOwner;
  final bool isOffline;
  final ValueChanged<String> onAction;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final (roleLabel, badgeBg, badgeFg) = switch (member.role) {
      MemberRoleDto.owner => ('Trưởng nhóm', colors.primaryContainer, colors.onPrimaryContainer),
      MemberRoleDto.admin => ('Quản trị', colors.secondaryContainer, colors.onSecondaryContainer),
      MemberRoleDto.member => (
          'Thành viên',
          colors.surfaceContainerHighest,
          colors.onSurfaceVariant,
        ),
    };

    return ListTile(
      dense: true,
      contentPadding: const EdgeInsets.symmetric(horizontal: AppSpacing.md, vertical: 2),
      leading: AppAvatar(displayName: member.displayName, seedId: member.userId, radius: 18),
      title: Text(member.displayName, maxLines: 1, overflow: TextOverflow.ellipsis),
      subtitle: Row(
        children: <Widget>[
          Flexible(
            child: Text('@${member.username}', maxLines: 1, overflow: TextOverflow.ellipsis),
          ),
          const SizedBox(width: AppSpacing.xs),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 1),
            decoration: BoxDecoration(
              color: badgeBg,
              borderRadius: BorderRadius.circular(AppRadii.pill),
            ),
            child: Text(
              roleLabel,
              style: Theme.of(context).textTheme.labelSmall?.copyWith(color: badgeFg, fontSize: 10),
            ),
          ),
        ],
      ),
      trailing: (canManage && !isOffline && !isSelf)
          ? PopupMenuButton<String>(
              iconSize: 18,
              onSelected: onAction,
              itemBuilder: (_) => <PopupMenuEntry<String>>[
                if (isOwner) ...<PopupMenuEntry<String>>[
                  const PopupMenuItem<String>(
                    value: 'owner',
                    child: Text('Chuyển quyền Trưởng nhóm'),
                  ),
                  const PopupMenuItem<String>(value: 'admin', child: Text('Đặt làm Quản trị')),
                  const PopupMenuItem<String>(value: 'member', child: Text('Đặt làm Thành viên')),
                ],
                const PopupMenuItem<String>(value: 'remove', child: Text('Xóa khỏi nhóm')),
              ],
            )
          : null,
    );
  }
}

/// Recent media and file list rendered inside `GroupInspectorPanel` without leaking raw IDs.
class GroupInspectorMediaSection extends StatelessWidget {
  const GroupInspectorMediaSection({required this.mediaItems, super.key});

  final List<MessageDto> mediaItems;

  String _safeFileLabel(MessageDto item) {
    final name = item.media?.fileName.trim() ?? '';
    return (name.isEmpty || looksLikeRawUuid(name)) ? 'Tệp đính kèm' : name;
  }

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Text('Media & tệp gần đây', style: Theme.of(context).textTheme.titleSmall),
        const SizedBox(height: AppSpacing.sm),
        if (mediaItems.isEmpty)
          Text(
            'Chưa có ảnh hoặc tệp nào trong cuộc trò chuyện',
            style: Theme.of(context).textTheme.bodySmall,
          )
        else
          Card(
            margin: EdgeInsets.zero,
            clipBehavior: Clip.antiAlias,
            child: Column(
              children: <Widget>[
                for (final item in mediaItems.take(8))
                  ListTile(
                    dense: true,
                    contentPadding: const EdgeInsets.symmetric(horizontal: AppSpacing.md),
                    leading: const Icon(Icons.insert_drive_file_outlined, size: 18),
                    title: Text(
                      _safeFileLabel(item),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                    subtitle: item.media != null
                        ? Text(
                            formatFileSize(item.media!.sizeBytes),
                            style: const TextStyle(
                              fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
                            ),
                          )
                        : null,
                  ),
              ],
            ),
          ),
      ],
    );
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
