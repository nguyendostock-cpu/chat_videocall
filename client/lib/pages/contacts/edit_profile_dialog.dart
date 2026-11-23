import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Dialog for updating the current user's display name and optional avatar path.
class EditProfileDialog extends StatefulWidget {
  const EditProfileDialog({
    required this.initialDisplayName,
    super.key,
  });

  final String initialDisplayName;

  @override
  State<EditProfileDialog> createState() => _EditProfileDialogState();
}

class _EditProfileDialogState extends State<EditProfileDialog> {
  late final TextEditingController _nameController;
  final _avatarController = TextEditingController();

  @override
  void initState() {
    super.initState();
    _nameController = TextEditingController(text: widget.initialDisplayName);
  }

  @override
  void dispose() {
    _nameController.dispose();
    _avatarController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Cập nhật hồ sơ'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          TextField(
            controller: _nameController,
            decoration: const InputDecoration(labelText: 'Tên hiển thị'),
          ),
          const SizedBox(height: AppSpacing.sm),
          TextField(
            controller: _avatarController,
            decoration: const InputDecoration(
              labelText: 'Đường dẫn ảnh đại diện (<= 5 MiB)',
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
            final name = _nameController.text.trim();
            final avatarPath = _avatarController.text.trim();
            Navigator.of(context).pop(
              (
                displayName: name.isNotEmpty ? name : null,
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
