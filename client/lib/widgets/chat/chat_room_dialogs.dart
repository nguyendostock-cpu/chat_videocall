import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/user_picker_sheet.dart';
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

/// Dialog for creating a new 1-1 or group conversation by searching `@username` / display name.
class CreateConversationDialog extends StatefulWidget {
  const CreateConversationDialog({super.key});

  @override
  State<CreateConversationDialog> createState() => _CreateConversationDialogState();
}

class _CreateConversationDialogState extends State<CreateConversationDialog> {
  final _searchController = TextEditingController();
  final _titleController = TextEditingController();
  List<UserProfileDto> _selectedUsers = const <UserProfileDto>[];
  var _isGroup = false;

  @override
  void dispose() {
    _searchController.dispose();
    _titleController.dispose();
    super.dispose();
  }

  void _onModeChanged(Set<bool> selection) {
    final nextIsGroup = selection.first;
    setState(() {
      _isGroup = nextIsGroup;
      if (!nextIsGroup && _selectedUsers.length > 1) {
        _selectedUsers = <UserProfileDto>[_selectedUsers.first];
      }
    });
  }

  void _submit() {
    final ids = resolvePickedUserIds(
      selectedUsers: _selectedUsers,
      fallbackRawInput: _searchController.text,
    );
    if (ids.isEmpty) return;
    final title = _titleController.text.trim();
    Navigator.of(context).pop(
      (
        isGroup: _isGroup,
        title: _isGroup && title.isNotEmpty ? title : null,
        memberIds: _isGroup ? ids : <String>[ids.first],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Tạo cuộc trò chuyện'),
      content: SizedBox(
        width: 400,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              SegmentedButton<bool>(
                segments: const <ButtonSegment<bool>>[
                  ButtonSegment<bool>(
                    value: false,
                    icon: Icon(Icons.person_outline, size: 18),
                    label: Text('Nhắn 1-1'),
                  ),
                  ButtonSegment<bool>(
                    value: true,
                    icon: Icon(Icons.group_outlined, size: 18),
                    label: Text('Tạo nhóm'),
                  ),
                ],
                selected: <bool>{_isGroup},
                onSelectionChanged: _onModeChanged,
              ),
              const SizedBox(height: AppSpacing.md),
              UserSearchPickerPanel(
                multiSelect: _isGroup,
                searchController: _searchController,
                selectedUsers: _selectedUsers,
                hintText: _isGroup
                    ? 'Tìm thành viên theo @username hoặc tên...'
                    : 'Tìm người nhận theo @username hoặc tên...',
                onSelectionChanged: (users) => setState(() => _selectedUsers = users),
              ),
              if (_isGroup) ...<Widget>[
                const SizedBox(height: AppSpacing.md),
                TextField(
                  controller: _titleController,
                  decoration: const InputDecoration(
                    labelText: 'Tên nhóm',
                    hintText: 'Nhập tên nhóm chat...',
                    isDense: true,
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Hủy'),
        ),
        FilledButton(
          onPressed: _submit,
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
        decoration: const InputDecoration(hintText: 'Nhập nội dung tin nhắn...'),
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
