import 'package:flutter/material.dart';

/// Bottom message composer bar with attachment picker and send trigger.
class MessageComposerBar extends StatelessWidget {
  const MessageComposerBar({
    required this.controller,
    required this.enabled,
    required this.onAttachMedia,
    required this.onSendText,
    super.key,
  });

  final TextEditingController controller;
  final bool enabled;
  final VoidCallback onAttachMedia;
  final VoidCallback onSendText;

  @override
  Widget build(BuildContext context) {
    return SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.all(8),
        child: Row(
          children: <Widget>[
            IconButton(
              tooltip: 'Đính kèm tệp',
              onPressed: enabled ? onAttachMedia : null,
              icon: const Icon(Icons.attach_file),
            ),
            Expanded(
              child: TextField(
                controller: controller,
                enabled: enabled,
                decoration: const InputDecoration(
                  hintText: 'Nhập tin nhắn...',
                  border: OutlineInputBorder(),
                  isDense: true,
                ),
                onSubmitted: (_) => onSendText(),
              ),
            ),
            const SizedBox(width: 8),
            IconButton(
              tooltip: 'Gửi',
              onPressed: enabled ? onSendText : null,
              icon: const Icon(Icons.send),
            ),
          ],
        ),
      ),
    );
  }
}
