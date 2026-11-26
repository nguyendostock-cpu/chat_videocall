import 'package:chat_client/shared/platform/media_picker_bridge.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
import 'package:chat_client/shared/sdk/sdk_types.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/chat_room_attachment_coordinator.dart';
import 'package:chat_client/widgets/chat/user_picker_sheet.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Injectable local file-path picker for Media Upload (`US-012`: path-only across FFI).
/// Defaults to the Option P1 native picker sheet (`showAttachmentSourcePicker`).
final mediaFilePathPickerProvider = Provider<Future<String?> Function(BuildContext)>((ref) {
  return defaultNativeMediaPathPicker;
});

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
    final result = (
      isGroup: _isGroup,
      title: _isGroup && title.isNotEmpty ? title : null,
      memberIds: _isGroup ? ids : <String>[ids.first],
    );
    Navigator.of(context).pop(result);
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
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Hủy')),
        FilledButton(onPressed: _submit, child: const Text('Tạo')),
      ],
    );
  }
}

/// Dialog for editing an existing sent text message within the 24-hour edit window.
class EditMessageDialog extends StatefulWidget {
  const EditMessageDialog({required this.initialBody, super.key});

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
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Hủy')),
        FilledButton(
          onPressed: () => Navigator.of(context).pop(_controller.text),
          child: const Text('Lưu'),
        ),
      ],
    );
  }
}

/// Opens the clean media Lightbox (for images), native File Action Sheet (for files), or
/// expired-media dialog without ever disclosing local filesystem paths.
Future<void> showMediaViewerDialog({
  required BuildContext context,
  required MessageDto message,
  required bool isExpired,
  required String? localPath,
  MediaPickerBridge? bridge,
}) {
  return openMediaViewerForMessage(
    context: context,
    message: message,
    isExpired: isExpired,
    localPath: localPath,
    bridge: bridge,
  );
}
