import 'dart:async';

import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/chat/group_details_controller.dart';
import 'package:chat_client/shared/sdk/core_events_provider.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/group_details_dialogs.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// `300dp` desktop right-side context inspector showing group info, RBAC members, and media.
class GroupInspectorPanel extends ConsumerWidget {
  const GroupInspectorPanel({
    required this.conversationId,
    required this.onClose,
    this.recentMediaMessages = const <MessageDto>[],
    this.onLeaveGroupCompleted,
    super.key,
  });

  final String conversationId;
  final VoidCallback onClose;
  final List<MessageDto> recentMediaMessages;
  final VoidCallback? onLeaveGroupCompleted;

  ConversationMemberDto? _findMember(List<ConversationMemberDto> members, String? userId) {
    if (userId == null) return null;
    for (final member in members) {
      if (member.userId == userId) return member;
    }
    return null;
  }

  Future<void> _showUpdateDialog(
    BuildContext context,
    WidgetRef ref,
    String currentTitle,
  ) async {
    final result = await showDialog<({String? title, String? avatarPath})>(
      context: context,
      builder: (_) => UpdateGroupDialog(initialTitle: currentTitle),
    );
    if (result == null || !context.mounted) return;
    await ref.read(groupDetailsProvider(conversationId).notifier).updateGroup(
          title: result.title,
          avatarFilePath: result.avatarPath,
        );
  }

  Future<void> _showAddMembersDialog(BuildContext context, WidgetRef ref) async {
    final raw = await showDialog<String>(
      context: context,
      builder: (_) => const AddMembersDialog(),
    );
    if (raw == null || !context.mounted) return;
    final ids = raw.split(',').map((e) => e.trim()).where((e) => e.isNotEmpty).toList();
    if (ids.isEmpty) return;
    await ref.read(groupDetailsProvider(conversationId).notifier).addMembers(ids);
  }

  Future<void> _leaveGroup(
    BuildContext context,
    WidgetRef ref,
    ConversationDetailDto detail,
    String currentUserId,
  ) async {
    final me = _findMember(detail.members, currentUserId);
    final others = detail.members.where((m) => m.userId != currentUserId).toList();
    String? successorId;

    if (me?.role == MemberRoleDto.owner && others.isNotEmpty) {
      successorId = await showOwnerSuccessorDialog(context: context, candidates: others);
      if (successorId == null || !context.mounted) return;
    } else {
      final confirmed = await showAdaptiveConfirmDialog(
        context: context,
        title: 'Rời nhóm',
        message: 'Bạn có chắc chắn muốn rời khỏi "${detail.summary.title}"?',
        confirmLabel: 'Rời nhóm',
        isDestructive: true,
      );
      if (confirmed != true || !context.mounted) return;
    }

    await ref.read(groupDetailsProvider(conversationId).notifier).removeMember(
          currentUserId,
          successorId: successorId,
        );
    if (!context.mounted) return;
    onLeaveGroupCompleted?.call();
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final detailAsync = ref.watch(groupDetailsProvider(conversationId));
    final currentUserId = ref.watch(authSessionProvider)?.user.id;
    final connectionState = ref.watch(connectionStateProvider);
    final colors = Theme.of(context).colorScheme;

    return ColoredBox(
      color: colors.surfaceContainerLow,
      child: SizedBox(
        width: AppSpacing.inspectorPaneWidth,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Padding(
              padding: const EdgeInsets.fromLTRB(
                AppSpacing.lg,
                AppSpacing.sm,
                AppSpacing.xs,
                AppSpacing.sm,
              ),
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: Text(
                      'Thông tin phòng',
                      style: Theme.of(context).textTheme.titleMedium,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  IconButton(
                    tooltip: 'Đóng ngăn thông tin (Esc)',
                    onPressed: onClose,
                    icon: const Icon(Icons.close),
                  ),
                ],
              ),
            ),
            const Divider(height: 1),
            Expanded(
              child: switch (detailAsync) {
                AsyncLoading() => const Center(child: AdaptiveLoadingIndicator()),
                AsyncError(:final error) => _InspectorErrorView(
                    message: resolveCoreErrorMessage(error),
                    onRetry: () => unawaited(
                      ref.read(groupDetailsProvider(conversationId).notifier).refresh(),
                    ),
                    onClose: onClose,
                  ),
                AsyncData(:final value) => _buildContent(
                    context,
                    ref,
                    value,
                    currentUserId,
                    connectionState == ConnectionStateDto.offline,
                  ),
              },
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildContent(
    BuildContext context,
    WidgetRef ref,
    ConversationDetailDto detail,
    String? currentUserId,
    bool isOffline,
  ) {
    final me = _findMember(detail.members, currentUserId);
    final canManage = me?.role == MemberRoleDto.owner || me?.role == MemberRoleDto.admin;
    final isOwner = me?.role == MemberRoleDto.owner;
    final mediaItems = recentMediaMessages
        .where((m) => (m.mediaId ?? m.media?.mediaId) != null && m.revokedAtMs == null)
        .toList();

    return AdaptiveScrollbar(
      builder: (context, scrollController) => ListView(
        controller: scrollController,
        physics: AppBreakpoints.scrollPhysicsFor(context),
        padding: const EdgeInsets.all(AppSpacing.lg),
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
                  onPressed: isOffline
                      ? null
                      : () => unawaited(_showUpdateDialog(context, ref, detail.summary.title)),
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
                  onPressed:
                      isOffline ? null : () => unawaited(_showAddMembersDialog(context, ref)),
                  icon: const Icon(Icons.person_add, size: 18),
                  label: const Text('Thêm'),
                ),
                OutlinedButton.icon(
                  onPressed: isOffline
                      ? null
                      : () async {
                          final invite = await ref
                              .read(groupDetailsProvider(conversationId).notifier)
                              .createGroupInvite();
                          if (!context.mounted) return;
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(content: Text('Mã mời nhóm: ${invite.code}')),
                          );
                        },
                  icon: const Icon(Icons.link, size: 18),
                  label: const Text('Mã mời'),
                ),
              ],
            ),
          ],
          const Divider(height: AppSpacing.xxl),
          Text(
            'Thành viên (${detail.members.length})',
            style: Theme.of(context).textTheme.titleSmall?.copyWith(
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
          const SizedBox(height: AppSpacing.sm),
          for (final member in detail.members)
            ListTile(
              dense: true,
              contentPadding: EdgeInsets.zero,
              title: Text(member.displayName, maxLines: 1, overflow: TextOverflow.ellipsis),
              subtitle: Text('@${member.username} • ${member.role.name.toUpperCase()}'),
              trailing: (canManage && !isOffline && member.userId != currentUserId)
                  ? PopupMenuButton<String>(
                      iconSize: 18,
                      onSelected: (action) => _handleMemberAction(ref, member.userId, action),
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
          const Divider(height: AppSpacing.xxl),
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
          if (detail.summary.isGroup && currentUserId != null) ...<Widget>[
            const SizedBox(height: AppSpacing.xl),
            OutlinedButton.icon(
              onPressed: isOffline
                  ? null
                  : () => unawaited(_leaveGroup(context, ref, detail, currentUserId)),
              icon: const Icon(Icons.exit_to_app),
              label: const Text('Rời nhóm'),
            ),
          ],
        ],
      ),
    );
  }

  Future<void> _handleMemberAction(WidgetRef ref, String userId, String action) async {
    final notifier = ref.read(groupDetailsProvider(conversationId).notifier);
    switch (action) {
      case 'remove':
        await notifier.removeMember(userId);
      case 'admin':
        await notifier.updateMemberRole(userId, MemberRoleDto.admin);
      case 'member':
        await notifier.updateMemberRole(userId, MemberRoleDto.member);
      case 'owner':
        await notifier.updateMemberRole(userId, MemberRoleDto.owner);
    }
  }

  String _formatBytes(int bytes) {
    if (bytes < 1024) return '$bytes B';
    if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(1)} KB';
    return '${(bytes / (1024 * 1024)).toStringAsFixed(1)} MB';
  }
}

class _InspectorErrorView extends StatelessWidget {
  const _InspectorErrorView({
    required this.message,
    required this.onRetry,
    required this.onClose,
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
