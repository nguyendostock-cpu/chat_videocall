import 'package:chat_client/entities/session/session_provider.dart';
import 'package:chat_client/features/chat/group_details_controller.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_errors.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/group_details_dialogs.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class GroupDetailsPage extends ConsumerWidget {
  const GroupDetailsPage({
    required this.conversationId,
    this.embeddedMode = false,
    super.key,
  });

  final String conversationId;
  final bool embeddedMode;

  ConversationMemberDto? _findMember(
    List<ConversationMemberDto> members,
    String? userId,
  ) {
    if (userId == null) return null;
    for (final member in members) {
      if (member.userId == userId) return member;
    }
    return null;
  }

  Future<void> _showUpdateTitleDialog(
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
      successorId = await showOwnerSuccessorDialog(
        context: context,
        candidates: others,
      );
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
    context.go(AppRoutes.home);
  }

  Future<void> _handleMemberAction(
    WidgetRef ref,
    String userId,
    String action,
  ) async {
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

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final detailAsync = ref.watch(groupDetailsProvider(conversationId));
    final currentUserId = ref.watch(authSessionProvider)?.user.id;

    return Scaffold(
      appBar: embeddedMode
          ? null
          : AppBar(
              title: const Text('Chi tiết hội thoại'),
            ),
      body: switch (detailAsync) {
        AsyncLoading() => const Center(child: AdaptiveLoadingIndicator()),
        AsyncError(:final error) => Center(
            child: Padding(
              padding: const EdgeInsets.all(AppSpacing.xxl),
              child: Text(resolveCoreErrorMessage(error)),
            ),
          ),
        AsyncData(value: final detail) => _buildContent(
            context,
            ref,
            detail,
            currentUserId,
          ),
      },
    );
  }

  Widget _buildContent(
    BuildContext context,
    WidgetRef ref,
    ConversationDetailDto detail,
    String? currentUserId,
  ) {
    final me = _findMember(detail.members, currentUserId);
    final canManage = me?.role == MemberRoleDto.owner || me?.role == MemberRoleDto.admin;
    final isOwner = me?.role == MemberRoleDto.owner;
    final horizontalPadding = AppBreakpoints.horizontalPaddingFor(
      MediaQuery.sizeOf(context).width,
    );

    return AdaptiveScrollbar(
      builder: (context, scrollController) => Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: AppSpacing.pageMaxWidth),
          child: ListView(
            controller: scrollController,
            physics: AppBreakpoints.scrollPhysicsFor(context),
            padding: EdgeInsets.symmetric(
              horizontal: horizontalPadding,
              vertical: AppSpacing.lg,
            ),
            children: <Widget>[
              ListTile(
                title: Text(
                  detail.summary.title,
                  style: Theme.of(context).textTheme.headlineSmall,
                ),
                subtitle: Text(
                  '${detail.members.length} thành viên',
                  style: const TextStyle(
                    fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
                  ),
                ),
                trailing: canManage
                    ? IconButton(
                        tooltip: 'Sửa thông tin nhóm',
                        onPressed: () => _showUpdateTitleDialog(
                          context,
                          ref,
                          detail.summary.title,
                        ),
                        icon: const Icon(Icons.edit),
                      )
                    : null,
              ),
              if (canManage) ...<Widget>[
                const SizedBox(height: AppSpacing.sm),
                Wrap(
                  spacing: AppSpacing.sm,
                  runSpacing: AppSpacing.sm,
                  children: <Widget>[
                    FilledButton.icon(
                      onPressed: () => _showAddMembersDialog(context, ref),
                      icon: const Icon(Icons.person_add),
                      label: const Text('Thêm thành viên'),
                    ),
                    OutlinedButton.icon(
                      onPressed: () async {
                        final invite = await ref
                            .read(groupDetailsProvider(conversationId).notifier)
                            .createGroupInvite();
                        if (!context.mounted) return;
                        ScaffoldMessenger.of(context).showSnackBar(
                          SnackBar(content: Text('Mã mời nhóm: ${invite.code}')),
                        );
                      },
                      icon: const Icon(Icons.link),
                      label: const Text('Tạo mã mời'),
                    ),
                  ],
                ),
              ],
              const Divider(height: AppSpacing.xxl),
              Text('Thành viên', style: Theme.of(context).textTheme.titleMedium),
              const SizedBox(height: AppSpacing.sm),
              for (final member in detail.members)
                ListTile(
                  title: Text(member.displayName),
                  subtitle: Text('@${member.username} • ${member.role.name.toUpperCase()}'),
                  trailing: (canManage && member.userId != currentUserId)
                      ? PopupMenuButton<String>(
                          onSelected: (value) => _handleMemberAction(ref, member.userId, value),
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
              if (detail.summary.isGroup && currentUserId != null) ...<Widget>[
                const SizedBox(height: AppSpacing.xxl),
                OutlinedButton.icon(
                  onPressed: () => _leaveGroup(context, ref, detail, currentUserId),
                  icon: const Icon(Icons.exit_to_app),
                  label: const Text('Rời nhóm'),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
