import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Pill-shaped search input with reactive clear button and desktop shortcut hint badge.
class AppSearchField extends StatelessWidget {
  const AppSearchField({
    required this.controller,
    required this.hintText,
    this.focusNode,
    this.onChanged,
    this.onSubmitted,
    this.onClear,
    this.showSubmitButton = false,
    this.submitTooltip,
    this.clearTooltip = 'Xóa',
    this.shortcutHint,
    this.autofocus = false,
    this.enabled = true,
    super.key,
  });

  final TextEditingController controller;
  final String hintText;
  final FocusNode? focusNode;
  final ValueChanged<String>? onChanged;
  final ValueChanged<String>? onSubmitted;
  final VoidCallback? onClear;
  final bool showSubmitButton;
  final String? submitTooltip;
  final String clearTooltip;
  final String? shortcutHint;
  final bool autofocus;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final enabledBorder = OutlineInputBorder(
      borderRadius: BorderRadius.circular(AppRadii.pill),
      borderSide: BorderSide(color: colors.outlineVariant),
    );
    final focusedBorder = OutlineInputBorder(
      borderRadius: BorderRadius.circular(AppRadii.pill),
      borderSide: BorderSide(color: colors.primary, width: 1.5),
    );

    return ValueListenableBuilder<TextEditingValue>(
      valueListenable: controller,
      builder: (context, value, _) {
        final hasText = value.text.isNotEmpty;
        final showShortcut =
            isDesktop && !hasText && shortcutHint != null && shortcutHint!.isNotEmpty;

        return TextField(
          controller: controller,
          focusNode: focusNode,
          autofocus: autofocus,
          enabled: enabled,
          textInputAction: TextInputAction.search,
          onChanged: onChanged,
          onSubmitted: onSubmitted,
          decoration: InputDecoration(
            hintText: hintText,
            isDense: true,
            filled: true,
            fillColor: colors.surfaceContainerHigh,
            contentPadding: const EdgeInsets.symmetric(
              horizontal: AppSpacing.md,
              vertical: AppSpacing.sm + 2,
            ),
            prefixIcon: Icon(Icons.search, size: 20, color: colors.onSurfaceVariant),
            suffixIcon: _buildSuffix(
              context: context,
              hasText: hasText,
              showShortcut: showShortcut,
            ),
            border: enabledBorder,
            enabledBorder: enabledBorder,
            focusedBorder: focusedBorder,
          ),
        );
      },
    );
  }

  Widget? _buildSuffix({
    required BuildContext context,
    required bool hasText,
    required bool showShortcut,
  }) {
    if (!hasText && !showShortcut && !showSubmitButton) return null;

    final colors = Theme.of(context).colorScheme;
    final textTheme = Theme.of(context).textTheme;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        if (hasText)
          IconButton(
            onPressed: enabled ? _handleClear : null,
            tooltip: clearTooltip,
            visualDensity: VisualDensity.compact,
            icon: const Icon(Icons.close, size: 18),
          ),
        if (showShortcut)
          Padding(
            padding: const EdgeInsets.only(right: AppSpacing.sm),
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: colors.surfaceContainerLowest,
                borderRadius: BorderRadius.circular(AppRadii.xs + 2),
                border: Border.all(color: colors.outlineVariant),
              ),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                child: Text(
                  shortcutHint!,
                  style: textTheme.labelSmall?.copyWith(color: colors.onSurfaceVariant),
                ),
              ),
            ),
          ),
        if (showSubmitButton)
          IconButton(
            onPressed: enabled ? () => onSubmitted?.call(controller.text) : null,
            tooltip: submitTooltip,
            visualDensity: VisualDensity.compact,
            icon: const Icon(Icons.arrow_forward, size: 18),
          ),
      ],
    );
  }

  void _handleClear() {
    controller.clear();
    onChanged?.call('');
    onClear?.call();
  }
}
