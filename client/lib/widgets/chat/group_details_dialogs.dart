import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_avatar.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/user_picker_sheet.dart';
import 'package:flutter/material.dart';

/// Dialog for updating a group conversation title and optional avatar path.
class UpdateGroupDialog extends StatefulWidget {
  const UpdateGroupDialog({
    required this.initialTitle,
    super.key,
  });

  final String initialTitle;

  @override
  State<UpdateGroupDialog> createState() => _UpdateGroupDialogState();
}

class _UpdateGroupDialogState extends State<UpdateGroupDialog> {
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
          const SizedBox(height: AppSpacing.sm),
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

/// Dialog for adding members via `@username` / display name search with comma fallback.
class AddMembersDialog extends StatefulWidget {
  const AddMembersDialog({
    this.excludedUserIds = const <String>{},
    super.key,
  });

  final Set<String> excludedUserIds;

  @override
  State<AddMembersDialog> createState() => _AddMembersDialogState();
}

class _AddMembersDialogState extends State<AddMembersDialog> {
  final _searchController = TextEditingController();
  List<UserProfileDto> _selectedUsers = const <UserProfileDto>[];

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Thêm thành viên'),
      content: SizedBox(
        width: 400,
        child: SingleChildScrollView(
          child: UserSearchPickerPanel(
            searchController: _searchController,
            selectedUsers: _selectedUsers,
            excludedUserIds: widget.excludedUserIds,
            onSelectionChanged: (users) => setState(() => _selectedUsers = users),
          ),
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Hủy'),
        ),
        FilledButton(
          onPressed: () {
            final ids = resolvePickedUserIds(
              selectedUsers: _selectedUsers,
              fallbackRawInput: _searchController.text,
            );
            Navigator.of(context).pop(ids);
          },
          child: const Text('Thêm'),
        ),
      ],
    );
  }
}

/// Prompts the current group owner to pick a successor before leaving the group.
Future<String?> showOwnerSuccessorDialog({
  required BuildContext context,
  required List<ConversationMemberDto> candidates,
}) {
  return showDialog<String>(
    context: context,
    builder: (dialogContext) {
      var selected = candidates.first.userId;
      return StatefulBuilder(
        builder: (context, setDialogState) {
          return AlertDialog(
            title: const Text('Chọn người kế nhiệm Trưởng nhóm'),
            content: DropdownButton<String>(
              value: selected,
              isExpanded: true,
              items: candidates
                  .map(
                    (member) => DropdownMenuItem<String>(
                      value: member.userId,
                      child: Row(
                        children: <Widget>[
                          AppAvatar(
                            displayName: member.displayName,
                            seedId: member.userId,
                            radius: 12,
                          ),
                          const SizedBox(width: AppSpacing.sm),
                          Expanded(
                            child: Text(
                              '${member.displayName} (@${member.username})',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                        ],
                      ),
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
}
