import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:chat_client/widgets/chat/message_context_menu.dart';
import 'package:flutter/material.dart';

/// Compact desktop hover action pill (`>= 32x32dp` buttons) attached to a chat message bubble.
class MessageHoverToolbar extends StatelessWidget {
  const MessageHoverToolbar({
    required this.actions,
    required this.onActionSelected,
    super.key,
  });

  final List<AdaptiveActionItem> actions;
  final ValueChanged<MessageMenuAction> onActionSelected;

  @override
  Widget build(BuildContext context) {
    if (actions.isEmpty) return const SizedBox.shrink();
    final colors = Theme.of(context).colorScheme;

    return Material(
      elevation: AppElevation.overlay,
      color: colors.surfaceContainerHigh,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(AppRadii.sm),
        side: BorderSide(color: colors.outlineVariant),
      ),
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.xs),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            for (final item in actions)
              Semantics(
                button: true,
                label: item.label,
                child: Tooltip(
                  message: item.label,
                  child: SizedBox(
                    width: AppSpacing.minDesktopTarget,
                    height: AppSpacing.minDesktopTarget,
                    child: IconButton(
                      style: IconButton.styleFrom(
                        minimumSize: const Size(
                          AppSpacing.minDesktopTarget,
                          AppSpacing.minDesktopTarget,
                        ),
                        fixedSize: const Size(
                          AppSpacing.minDesktopTarget,
                          AppSpacing.minDesktopTarget,
                        ),
                        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                        padding: EdgeInsets.zero,
                      ),
                      iconSize: 16,
                      color: item.isDestructive ? colors.error : colors.onSurfaceVariant,
                      onPressed: () {
                        final action = MessageMenuAction.values.firstWhere(
                          (value) => value.name == item.id,
                          orElse: () => MessageMenuAction.copy,
                        );
                        onActionSelected(action);
                      },
                      icon: Icon(item.icon),
                    ),
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}
