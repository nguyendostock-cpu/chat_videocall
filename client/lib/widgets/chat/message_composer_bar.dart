import 'package:chat_client/shared/l10n/l10n_media_messages.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/shared/ui/conversation_preview_formatter.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Bottom tonal composer bar with attachment staging tray, desktop `Enter`/`Shift+Enter`,
/// and `Ctrl/Cmd+V` clipboard image paste delegation.
class MessageComposerBar extends StatefulWidget {
  const MessageComposerBar({
    required this.controller,
    required this.enabled,
    required this.onAttachMedia,
    required this.onSendText,
    this.focusNode,
    this.attachEnabled = true,
    this.hasPendingAttachment = false,
    this.canSendPendingAttachment = false,
    this.attachmentTray,
    this.onPasteShortcut,
    super.key,
  });

  final TextEditingController controller;
  final bool enabled;
  final VoidCallback onAttachMedia;
  final VoidCallback onSendText;
  final FocusNode? focusNode;
  final bool attachEnabled;
  final bool hasPendingAttachment;
  final bool canSendPendingAttachment;
  final Widget? attachmentTray;
  final VoidCallback? onPasteShortcut;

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

  bool _canSubmit(String text) {
    if (!widget.enabled) return false;
    if (widget.hasPendingAttachment) return widget.canSendPendingAttachment;
    return text.trim().isNotEmpty;
  }

  KeyEventResult _handleKeyEvent(FocusNode node, KeyEvent event, {required bool isDesktop}) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    final key = event.logicalKey;
    final keys = HardwareKeyboard.instance.logicalKeysPressed;

    if (widget.enabled && widget.onPasteShortcut != null && key == LogicalKeyboardKey.keyV) {
      final isApple = AppBreakpoints.isApplePlatform(Theme.of(context).platform);
      final hasPrimary = isApple
          ? (keys.contains(LogicalKeyboardKey.metaLeft) ||
              keys.contains(LogicalKeyboardKey.metaRight))
          : (keys.contains(LogicalKeyboardKey.controlLeft) ||
              keys.contains(LogicalKeyboardKey.controlRight));
      final hasExtra = keys.contains(LogicalKeyboardKey.altLeft) ||
          keys.contains(LogicalKeyboardKey.altRight) ||
          keys.contains(LogicalKeyboardKey.shiftLeft) ||
          keys.contains(LogicalKeyboardKey.shiftRight);
      if (hasPrimary && !hasExtra) {
        widget.onPasteShortcut!();
        return KeyEventResult.handled;
      }
    }

    if (!isDesktop) return KeyEventResult.ignored;
    final isEnter = key == LogicalKeyboardKey.enter || key == LogicalKeyboardKey.numpadEnter;
    if (!isEnter) return KeyEventResult.ignored;

    final hasShift =
        keys.contains(LogicalKeyboardKey.shiftLeft) || keys.contains(LogicalKeyboardKey.shiftRight);
    if (hasShift) return KeyEventResult.ignored;

    if (_canSubmit(widget.controller.text)) {
      widget.onSendText();
      _effectiveFocusNode.requestFocus();
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final colors = Theme.of(context).colorScheme;
    final locale = resolveAppLocale(context);
    final targetSize = isDesktop ? 36.0 : AppSpacing.minTouchTarget;

    return Material(
      color: colors.surfaceContainerLow,
      child: DecoratedBox(
        decoration: BoxDecoration(
          border: Border(top: BorderSide(color: colors.outlineVariant)),
        ),
        child: SafeArea(
          top: false,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              if (widget.attachmentTray != null) widget.attachmentTray!,
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppSpacing.sm,
                  vertical: AppSpacing.sm,
                ),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.end,
                  children: <Widget>[
                    IconButton(
                      tooltip: L10nMediaMessages.resolve(
                        L10nMediaMessages.pickerTitle,
                        locale: locale,
                      ),
                      style: IconButton.styleFrom(minimumSize: Size.square(targetSize)),
                      onPressed:
                          (widget.enabled && widget.attachEnabled) ? widget.onAttachMedia : null,
                      icon: const Icon(Icons.attach_file),
                    ),
                    Expanded(child: _buildPillField(colors, isDesktop, locale)),
                    const SizedBox(width: AppSpacing.sm),
                    _buildSendButton(colors, isDesktop, targetSize, locale),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildPillField(ColorScheme colors, bool isDesktop, String locale) {
    final hintText = widget.hasPendingAttachment
        ? L10nMediaMessages.resolve(L10nMediaMessages.stagingCaptionHint, locale: locale)
        : L10nMediaMessages.resolve(L10nMediaMessages.composerInputHint, locale: locale);
    final textField = TextField(
      controller: widget.controller,
      focusNode: _effectiveFocusNode,
      enabled: widget.enabled,
      minLines: 1,
      maxLines: isDesktop ? 5 : 4,
      keyboardType: isDesktop ? TextInputType.multiline : TextInputType.text,
      textInputAction: isDesktop ? TextInputAction.newline : TextInputAction.send,
      decoration: InputDecoration(
        hintText: hintText,
        filled: false,
        border: InputBorder.none,
        enabledBorder: InputBorder.none,
        focusedBorder: InputBorder.none,
        contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
        isDense: true,
      ),
      onSubmitted: isDesktop
          ? null
          : (_) {
              if (_canSubmit(widget.controller.text)) widget.onSendText();
            },
    );

    final interceptKeys = isDesktop || widget.onPasteShortcut != null;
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
      child: interceptKeys
          ? Focus(
              onKeyEvent: (node, event) => _handleKeyEvent(node, event, isDesktop: isDesktop),
              child: textField,
            )
          : textField,
    );
  }

  Widget _buildSendButton(ColorScheme colors, bool isDesktop, double targetSize, String locale) {
    return ValueListenableBuilder<TextEditingValue>(
      valueListenable: widget.controller,
      builder: (context, value, _) {
        final isActive = _canSubmit(value.text);
        final bg = isActive ? colors.primary : colors.surfaceContainerHigh;
        final fg = isActive ? colors.onPrimary : colors.onSurfaceVariant;
        return AnimatedContainer(
          duration: AppDurations.resolve(context, AppDurations.fast),
          curve: AppDurations.curve,
          decoration: BoxDecoration(color: bg, shape: BoxShape.circle),
          child: IconButton(
            tooltip: L10nMediaMessages.resolve(
              isDesktop
                  ? L10nMediaMessages.composerSendDesktopTooltip
                  : L10nMediaMessages.composerSendTooltip,
              locale: locale,
            ),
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
