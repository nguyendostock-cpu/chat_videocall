import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/sdk/sdk_chat_types.dart';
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
  return showDialog<void>(
    context: context,
    builder: (dialogContext) {
      return AlertDialog(
        title: Text(message.media?.fileName ?? 'Tệp đính kèm'),
        content: isExpired
            ? Text(L10nKeys.resolve(L10nKeys.errorMediaExpired))
            : Text(
                localPath != null
                    ? 'Đã tải về bộ nhớ đệm: $localPath'
                    : 'Không thể tải tệp đính kèm.',
              ),
        actions: <Widget>[
          TextButton(
            onPressed: () => Navigator.of(dialogContext).pop(),
            child: const Text('Đóng'),
          ),
        ],
      );
    },
  );
}
