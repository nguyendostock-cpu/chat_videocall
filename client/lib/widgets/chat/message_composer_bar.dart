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
    final targetSize = isDesktop ? 36.0 : AppSpacing.minTouchTarget;

    return Material(
      color: colors.surfaceContainerLow,
      child: DecoratedBox(
        decoration: BoxDecoration(border: Border(top: BorderSide(color: colors.outlineVariant))),
        child: SafeArea(
          top: false,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppSpacing.sm, vertical: AppSpacing.sm),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: <Widget>[
                IconButton(
                  tooltip: 'Đính kèm tệp',
                  style: IconButton.styleFrom(minimumSize: Size.square(targetSize)),
                  onPressed: widget.enabled ? widget.onAttachMedia : null,
                  icon: const Icon(Icons.attach_file),
                ),
                Expanded(child: _buildPillField(colors, isDesktop)),
                const SizedBox(width: AppSpacing.sm),
                _buildSendButton(colors, isDesktop, targetSize),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildPillField(ColorScheme colors, bool isDesktop) {
    final textField = TextField(
      controller: widget.controller,
      focusNode: _effectiveFocusNode,
      enabled: widget.enabled,
      minLines: 1,
      maxLines: isDesktop ? 5 : 4,
      keyboardType: isDesktop ? TextInputType.multiline : TextInputType.text,
      textInputAction: isDesktop ? TextInputAction.newline : TextInputAction.send,
      decoration: const InputDecoration(
        hintText: 'Nhập tin nhắn...',
        filled: false,
        border: InputBorder.none,
        enabledBorder: InputBorder.none,
        focusedBorder: InputBorder.none,
        contentPadding: EdgeInsets.symmetric(horizontal: 16, vertical: 10),
        isDense: true,
      ),
      onSubmitted: isDesktop ? null : (_) => widget.onSendText(),
    );

    return ListenableBuilder(
      listenable: _effectiveFocusNode,
      builder: (context, child) {
        final hasFocus = _effectiveFocusNode.hasFocus && widget.enabled;
        return DecoratedBox(
          decoration: BoxDecoration(
            color: colors.surfaceContainerHigh,
            borderRadius: BorderRadius.circular(24),
            border: Border.all(
              color: hasFocus ? colors.primary : colors.outlineVariant,
              width: hasFocus ? 1.5 : 1.0,
            ),
          ),
          child: child,
        );
      },
      child: isDesktop ? Focus(onKeyEvent: _handleDesktopKeyEvent, child: textField) : textField,
    );
  }

  Widget _buildSendButton(ColorScheme colors, bool isDesktop, double targetSize) {
    return ValueListenableBuilder<TextEditingValue>(
      valueListenable: widget.controller,
      builder: (context, value, _) {
        final isActive = widget.enabled && value.text.trim().isNotEmpty;
        final bg = isActive ? colors.primary : colors.surfaceContainerHigh;
        final fg = isActive ? colors.onPrimary : colors.onSurfaceVariant;
        return AnimatedContainer(
          duration: AppDurations.resolve(context, AppDurations.fast),
          curve: AppDurations.curve,
          decoration: BoxDecoration(color: bg, shape: BoxShape.circle),
          child: IconButton(
            tooltip: isDesktop ? 'Gửi (Enter · Shift+Enter xuống dòng)' : 'Gửi',
            style: IconButton.styleFrom(
              shape: const CircleBorder(),
              minimumSize: Size.square(targetSize),
              foregroundColor: fg,
              disabledForegroundColor: colors.onSurfaceVariant,
            ),
            onPressed: isActive ? widget.onSendText : null,
            icon: const Icon(Icons.send, size: 18),
          ),
        );
      },
    );
  }
}
