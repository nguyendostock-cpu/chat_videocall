import 'package:chat_client/core/router.dart';
import 'package:chat_client/core/sdk_interface.dart';
import 'package:chat_client/features/auth/auth_controller.dart';
import 'package:chat_client/features/chat/group_details_controller.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class GroupDetailsScreen extends ConsumerWidget {
  const GroupDetailsScreen({
    required this.conversationId,
    super.key,
  });

  final String conversationId;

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
      builder: (_) => _UpdateGroupDialog(initialTitle: currentTitle),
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
      builder: (_) => const _AddMembersDialog(),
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
      successorId = await showDialog<String>(
        context: context,
        builder: (dialogContext) {
          var selected = others.first.userId;
          return StatefulBuilder(
            builder: (context, setDialogState) {
              return AlertDialog(
                title: const Text('Chọn người kế nhiệm OWNER'),
                content: DropdownButton<String>(
                  value: selected,
                  isExpanded: true,
                  items: others
                      .map(
                        (member) => DropdownMenuItem<String>(
                          value: member.userId,
                          child: Text(member.displayName),
                        ),
                      )
                      .toList(),
                  onChanged: (value) {
                    if (value != null) {
                      setDialogState(() {
                        selected = value;
                      });
                    }
                  },
                ),
                actions: <Widget>[
                  TextButton(
                    onPressed: () => Navigator.of(dialogContext).pop(),
                    child: const Text('Hủy'),
                  ),
                  FilledButton(
                    onPressed: () => Navigator.of(dialogContext).pop(selected),
                    child: const Text('Chuyển quyền & Rời nhóm'),
                  ),
                ],
              );
            },
          );
        },
      );
      if (successorId == null || !context.mounted) return;
    }

    await ref.read(groupDetailsProvider(conversationId).notifier).removeMember(
          currentUserId,
          successorId: successorId,
        );
    if (!context.mounted) return;
    context.go(AppRoutes.home);
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final detailAsync = ref.watch(groupDetailsProvider(conversationId));
    final currentUserId = ref.watch(authSessionProvider)?.user.id;

    return Scaffold(
      appBar: AppBar(title: const Text('Chi tiết hội thoại')),
      body: switch (detailAsync) {
        AsyncLoading() => const Center(child: CircularProgressIndicator()),
        AsyncError(:final error) => Center(
            child: Padding(
              padding: const EdgeInsets.all(24),
              child: Text(resolveCoreErrorMessage(error)),
            ),
          ),
        AsyncData(value: final detail) => Builder(
            builder: (context) {
              final me = _findMember(detail.members, currentUserId);
              final canManage = me?.role == MemberRoleDto.owner || me?.role == MemberRoleDto.admin;
              final isOwner = me?.role == MemberRoleDto.owner;

              return ListView(
                padding: const EdgeInsets.all(16),
                children: <Widget>[
                  ListTile(
                    title: Text(
                      detail.summary.title,
                      style: Theme.of(context).textTheme.headlineSmall,
                    ),
                    subtitle: Text('${detail.members.length} thành viên'),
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
                    const SizedBox(height: 8),
                    Wrap(
                      spacing: 8,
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
                  const Divider(height: 24),
                  Text('Thành viên', style: Theme.of(context).textTheme.titleMedium),
                  const SizedBox(height: 8),
                  for (final member in detail.members)
                    ListTile(
                      title: Text(member.displayName),
                      subtitle: Text('@${member.username} • ${member.role.name.toUpperCase()}'),
                      trailing: (canManage && member.userId != currentUserId)
                          ? PopupMenuButton<String>(
                              onSelected: (value) async {
                                final notifier = ref.read(
                                  groupDetailsProvider(conversationId).notifier,
                                );
                                if (value == 'remove') {
                                  await notifier.removeMember(member.userId);
                                } else if (value == 'admin') {
                                  await notifier.updateMemberRole(
                                    member.userId,
                                    MemberRoleDto.admin,
                                  );
                                } else if (value == 'member') {
                                  await notifier.updateMemberRole(
                                    member.userId,
                                    MemberRoleDto.member,
                                  );
                                } else if (value == 'owner') {
                                  await notifier.updateMemberRole(
                                    member.userId,
                                    MemberRoleDto.owner,
                                  );
                                }
                              },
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
                    const SizedBox(height: 24),
                    OutlinedButton.icon(
                      onPressed: () => _leaveGroup(context, ref, detail, currentUserId),
                      icon: const Icon(Icons.exit_to_app),
                      label: const Text('Rời nhóm'),
                    ),
                  ],
                ],
              );
            },
          ),
      },
    );
  }
}

class _UpdateGroupDialog extends StatefulWidget {
  const _UpdateGroupDialog({required this.initialTitle});

  final String initialTitle;

  @override
  State<_UpdateGroupDialog> createState() => _UpdateGroupDialogState();
}

class _UpdateGroupDialogState extends State<_UpdateGroupDialog> {
  late final TextEditingController _titleController;
  final _avatarController = TextEditingController();

  @override
  void initState() {
    super.initState();
    _titleController = TextEditingController(text: widget.initialTitle);
  }

  @override
  void dispose() {
    _titleController.dispose();
    _avatarController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Cập nhật thông tin nhóm'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          TextField(
            controller: _titleController,
            decoration: const InputDecoration(labelText: 'Tên nhóm'),
          ),
          const SizedBox(height: 8),
          TextField(
            controller: _avatarController,
            decoration: const InputDecoration(
              labelText: 'Đường dẫn ảnh đại diện mới (tùy chọn)',
            ),
          ),
        ],
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Hủy'),
        ),
        FilledButton(
          onPressed: () {
            final newTitle = _titleController.text.trim();
            final avatarPath = _avatarController.text.trim();
            Navigator.of(context).pop(
              (
                title: newTitle.isNotEmpty ? newTitle : null,
                avatarPath: avatarPath.isNotEmpty ? avatarPath : null,
              ),
            );
          },
          child: const Text('Lưu'),
        ),
      ],
    );
  }
}

class _AddMembersDialog extends StatefulWidget {
  const _AddMembersDialog();

  @override
  State<_AddMembersDialog> createState() => _AddMembersDialogState();
}

class _AddMembersDialogState extends State<_AddMembersDialog> {
  final _controller = TextEditingController();

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Thêm thành viên'),
      content: TextField(
        controller: _controller,
        decoration: const InputDecoration(
          labelText: 'User ID (cách nhau bằng dấu phẩy)',
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Hủy'),
        ),
        FilledButton(
          onPressed: () => Navigator.of(context).pop(_controller.text),
          child: const Text('Thêm'),
        ),
      ],
    );
  }
}
