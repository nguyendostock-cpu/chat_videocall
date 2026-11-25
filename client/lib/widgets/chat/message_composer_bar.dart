import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Bottom tonal message composer bar with attachment picker and desktop `Enter` / `Shift+Enter`.
class MessageComposerBar extends StatefulWidget {
  const MessageComposerBar({
    required this.controller,
    required this.enabled,
    required this.onAttachMedia,
    required this.onSendText,
    this.focusNode,
    super.key,
  });

  final TextEditingController controller;
  final bool enabled;
  final VoidCallback onAttachMedia;
  final VoidCallback onSendText;
  final FocusNode? focusNode;

  @override
  State<MessageComposerBar> createState() => _MessageComposerBarState();
}

class _MessageComposerBarState extends State<MessageComposerBar> {
  FocusNode? _ownedFocusNode;

  FocusNode get _effectiveFocusNode {
    return widget.focusNode ?? (_ownedFocusNode ??= FocusNode());
  }

  @override
  void dispose() {
    _ownedFocusNode?.dispose();
    super.dispose();
  }

  KeyEventResult _handleDesktopKeyEvent(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    final key = event.logicalKey;
    final isEnter = key == LogicalKeyboardKey.enter || key == LogicalKeyboardKey.numpadEnter;
    if (!isEnter) return KeyEventResult.ignored;

    final keys = HardwareKeyboard.instance.logicalKeysPressed;
    final hasShift =
        keys.contains(LogicalKeyboardKey.shiftLeft) || keys.contains(LogicalKeyboardKey.shiftRight);
    if (hasShift) {
      return KeyEventResult.ignored;
    }

    if (widget.enabled) {
      widget.onSendText();
      _effectiveFocusNode.requestFocus();
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final colors = Theme.of(context).colorScheme;
    final pillBorder = OutlineInputBorder(
      borderRadius: BorderRadius.circular(24),
      borderSide: BorderSide.none,
    );

    final textField = TextField(
      controller: widget.controller,
      focusNode: _effectiveFocusNode,
      enabled: widget.enabled,
      minLines: 1,
      maxLines: isDesktop ? 5 : 4,
      keyboardType: isDesktop ? TextInputType.multiline : TextInputType.text,
      textInputAction: isDesktop ? TextInputAction.newline : TextInputAction.send,
      decoration: InputDecoration(
        hintText:
            isDesktop ? 'Nhập tin nhắn... (Enter gửi, Shift+Enter xuống dòng)' : 'Nhập tin nhắn...',
        filled: true,
        fillColor: colors.surfaceContainerHigh,
        border: pillBorder,
        enabledBorder: pillBorder,
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(24),
          borderSide: BorderSide(color: colors.primary.withValues(alpha: 0.6)),
        ),
        contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
        isDense: true,
      ),
      onSubmitted: isDesktop ? null : (_) => widget.onSendText(),
    );

    return Material(
      color: colors.surfaceContainerLow,
      child: DecoratedBox(
        decoration: BoxDecoration(
          border: Border(top: BorderSide(color: colors.outlineVariant.withValues(alpha: 0.6))),
        ),
        child: SafeArea(
          top: false,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppSpacing.sm, vertical: AppSpacing.sm),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: <Widget>[
                IconButton(
                  tooltip: 'Đính kèm tệp',
                  onPressed: widget.enabled ? widget.onAttachMedia : null,
                  icon: const Icon(Icons.attach_file),
                ),
                Expanded(
                  child: isDesktop
                      ? Focus(onKeyEvent: _handleDesktopKeyEvent, child: textField)
                      : textField,
                ),
                const SizedBox(width: AppSpacing.sm),
                IconButton.filled(
                  tooltip: 'Gửi',
                  style: IconButton.styleFrom(
                    shape: const CircleBorder(),
                    backgroundColor: colors.primary,
                    foregroundColor: colors.onPrimary,
                  ),
                  onPressed: widget.enabled ? widget.onSendText : null,
                  icon: const Icon(Icons.send, size: 18),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
