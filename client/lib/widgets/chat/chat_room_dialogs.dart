import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/cupertino.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Injectable local file-path picker for Media Upload (`US-012`: path-only across FFI).
final mediaFilePathPickerProvider = Provider<Future<String?> Function(BuildContext)>((ref) {
  return (context) {
    return showDialog<String>(
      context: context,
      builder: (_) => const MediaPathPickerDialog(),
    );
  };
});

/// Prompts the user for a local media file path to stream through `core-sdk`.
class MediaPathPickerDialog extends StatefulWidget {
  const MediaPathPickerDialog({super.key});

  @override
  State<MediaPathPickerDialog> createState() => _MediaPathPickerDialogState();
}

class _MediaPathPickerDialogState extends State<MediaPathPickerDialog> {
  final _controller = TextEditingController();

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Chọn đường dẫn tệp đính kèm'),
      content: TextField(
        controller: _controller,
        decoration: const InputDecoration(
          labelText: 'Đường dẫn tệp cục bộ',
          hintText: '/path/to/image.jpg',
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Hủy'),
        ),
        FilledButton(
          onPressed: () {
            final path = _controller.text.trim();
            Navigator.of(context).pop(path.isEmpty ? null : path);
          },
          child: const Text('Gửi'),
        ),
      ],
    );
  }
}

/// Dialog for creating a new 1-1 or group conversation.
class CreateConversationDialog extends StatefulWidget {
  const CreateConversationDialog({super.key});

  @override
  State<CreateConversationDialog> createState() => _CreateConversationDialogState();
}

class _CreateConversationDialogState extends State<CreateConversationDialog> {
  final _membersController = TextEditingController();
  final _titleController = TextEditingController();
  var _isGroup = false;

  @override
  void dispose() {
    _membersController.dispose();
    _titleController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Tạo cuộc trò chuyện'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            SwitchListTile.adaptive(
              title: const Text('Nhóm chat'),
              value: _isGroup,
              onChanged: (value) => setState(() => _isGroup = value),
            ),
            if (_isGroup)
              TextField(
                controller: _titleController,
                decoration: const InputDecoration(labelText: 'Tên nhóm'),
              ),
            const SizedBox(height: AppSpacing.sm),
            TextField(
              controller: _membersController,
              decoration: const InputDecoration(
                labelText: 'User ID thành viên (cách nhau bằng dấu phẩy)',
              ),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Hủy'),
        ),
        FilledButton(
          onPressed: () {
            final ids = _membersController.text
                .split(',')
                .map((e) => e.trim())
                .where((e) => e.isNotEmpty)
                .toList();
            if (ids.isEmpty) return;
            final title = _titleController.text.trim();
            Navigator.of(context).pop(
              (
                isGroup: _isGroup,
                title: _isGroup && title.isNotEmpty ? title : null,
                memberIds: ids,
              ),
            );
          },
          child: const Text('Tạo'),
        ),
      ],
    );
  }
}

/// Dialog for editing an existing sent text message within the 24-hour edit window.
class EditMessageDialog extends StatefulWidget {
  const EditMessageDialog({
    required this.initialBody,
    super.key,
  });

  final String initialBody;

  @override
  State<EditMessageDialog> createState() => _EditMessageDialogState();
}

class _EditMessageDialogState extends State<EditMessageDialog> {
  late final TextEditingController _controller;

  @override
  void initState() {
    super.initState();
    _controller = TextEditingController(text: widget.initialBody);
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Chỉnh sửa tin nhắn'),
      content: TextField(
        controller: _controller,
        maxLines: 3,
        decoration: const InputDecoration(border: OutlineInputBorder()),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Hủy'),
        ),
        FilledButton(
          onPressed: () => Navigator.of(context).pop(_controller.text),
          child: const Text('Lưu'),
        ),
      ],
    );
  }
}

/// Displays the downloaded attachment path or expired-media error notice.
Future<void> showMediaViewerDialog({
  required BuildContext context,
  required MessageDto message,
  required bool isExpired,
  required String? localPath,
}) {
  final isApple = AppBreakpoints.isApplePlatform(Theme.of(context).platform);
  final contentText = isExpired
      ? L10nKeys.resolve(L10nKeys.errorMediaExpired)
      : (localPath != null ? 'Đã tải về bộ nhớ đệm: $localPath' : 'Không thể tải tệp đính kèm.');

  return showAdaptiveDialog<void>(
    context: context,
    builder: (dialogContext) {
      return AlertDialog.adaptive(
        title: Text(message.media?.fileName ?? 'Tệp đính kèm'),
        content: Text(contentText),
        actions: isApple
            ? <Widget>[
                CupertinoDialogAction(
                  isDefaultAction: true,
                  onPressed: () => Navigator.of(dialogContext).pop(),
                  child: const Text('Đóng'),
                ),
              ]
            : <Widget>[
                TextButton(
                  onPressed: () => Navigator.of(dialogContext).pop(),
                  child: const Text('Đóng'),
                ),
              ],
      );
    },
  );
}
