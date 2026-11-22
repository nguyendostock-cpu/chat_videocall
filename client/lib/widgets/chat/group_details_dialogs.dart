import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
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

/// Dialog for adding one or more comma-separated user IDs to a group.
class AddMembersDialog extends StatefulWidget {
  const AddMembersDialog({super.key});

  @override
  State<AddMembersDialog> createState() => _AddMembersDialogState();
}

class _AddMembersDialogState extends State<AddMembersDialog> {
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
            title: const Text('Chọn người kế nhiệm OWNER'),
            content: DropdownButton<String>(
              value: selected,
              isExpanded: true,
              items: candidates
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
}
