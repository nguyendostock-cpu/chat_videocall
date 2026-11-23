import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/cupertino.dart';
import 'package:flutter/material.dart';

/// Descriptor for an action shown in a desktop context menu or mobile action sheet.
class AdaptiveActionItem {
  const AdaptiveActionItem({
    required this.id,
    required this.label,
    required this.icon,
    this.isDestructive = false,
    this.showDividerBefore = false,
  });

  final String id;
  final String label;
  final IconData icon;
  final bool isDestructive;
  final bool showDividerBefore;
}

/// Shows an adaptive confirmation dialog (`Cupertino` actions on Apple, Material 3 elsewhere).
Future<bool?> showAdaptiveConfirmDialog({
  required BuildContext context,
  required String title,
  required String message,
  required String confirmLabel,
  String cancelLabel = 'Hủy',
  bool isDestructive = false,
}) {
  final isApple = AppBreakpoints.isApplePlatform(Theme.of(context).platform);
  final colors = Theme.of(context).colorScheme;

  return showAdaptiveDialog<bool>(
    context: context,
    builder: (dialogContext) {
      return AlertDialog.adaptive(
        title: Text(title),
        content: Text(message),
        actions: isApple
            ? <Widget>[
                CupertinoDialogAction(
                  onPressed: () => Navigator.of(dialogContext).pop(false),
                  child: Text(cancelLabel),
                ),
                CupertinoDialogAction(
                  isDefaultAction: !isDestructive,
                  isDestructiveAction: isDestructive,
                  onPressed: () => Navigator.of(dialogContext).pop(true),
                  child: Text(confirmLabel),
                ),
              ]
            : <Widget>[
                TextButton(
                  onPressed: () => Navigator.of(dialogContext).pop(false),
                  child: Text(cancelLabel),
                ),
                FilledButton(
                  style: isDestructive
                      ? FilledButton.styleFrom(
                          backgroundColor: colors.error,
                          foregroundColor: colors.onError,
                        )
                      : null,
                  onPressed: () => Navigator.of(dialogContext).pop(true),
                  child: Text(confirmLabel),
                ),
              ],
      );
    },
  );
}

/// Presents [actions] as a desktop popup menu at [globalPosition] or a mobile bottom sheet.
Future<String?> showAdaptiveActionMenu({
  required BuildContext context,
  required List<AdaptiveActionItem> actions,
  Offset? globalPosition,
  String? sheetTitle,
}) {
  if (actions.isEmpty) return Future<String?>.value();

  if (globalPosition != null) {
    final overlayBox = Overlay.of(context).context.findRenderObject() as RenderBox?;
    final overlaySize = overlayBox?.size ?? MediaQuery.sizeOf(context);
    final position = RelativeRect.fromRect(
      Rect.fromLTWH(globalPosition.dx, globalPosition.dy, 1, 1),
      Offset.zero & overlaySize,
    );
    final entries = <PopupMenuEntry<String>>[];
    final errorColor = Theme.of(context).colorScheme.error;
    for (final item in actions) {
      if (item.showDividerBefore && entries.isNotEmpty) {
        entries.add(const PopupMenuDivider());
      }
      entries.add(
        PopupMenuItem<String>(
          value: item.id,
          child: Row(
            children: <Widget>[
              Icon(
                item.icon,
                size: 18,
                color: item.isDestructive ? errorColor : null,
              ),
              const SizedBox(width: AppSpacing.md),
              Flexible(
                child: Text(
                  item.label,
                  style: item.isDestructive ? TextStyle(color: errorColor) : null,
                ),
              ),
            ],
          ),
        ),
      );
    }
    return showMenu<String>(
      context: context,
      position: position,
      elevation: AppElevation.overlay,
      items: entries,
    );
  }

  return showModalBottomSheet<String>(
    context: context,
    showDragHandle: true,
    builder: (sheetContext) {
      final errorColor = Theme.of(sheetContext).colorScheme.error;
      return SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            if (sheetTitle != null)
              Padding(
                padding: const EdgeInsets.fromLTRB(
                  AppSpacing.lg,
                  0,
                  AppSpacing.lg,
                  AppSpacing.sm,
                ),
                child: Text(
                  sheetTitle,
                  style: Theme.of(sheetContext).textTheme.titleSmall,
                ),
              ),
            for (final item in actions)
              ConstrainedBox(
                constraints: const BoxConstraints(minHeight: AppSpacing.minTouchTarget),
                child: ListTile(
                  leading: Icon(
                    item.icon,
                    color: item.isDestructive ? errorColor : null,
                  ),
                  title: Text(
                    item.label,
                    style: item.isDestructive ? TextStyle(color: errorColor) : null,
                  ),
                  onTap: () => Navigator.of(sheetContext).pop(item.id),
                ),
              ),
            const SizedBox(height: AppSpacing.sm),
          ],
        ),
      );
    },
  );
}

/// Platform-adaptive loading spinner (`CupertinoActivityIndicator` on iOS/macOS, M3 elsewhere).
class AdaptiveLoadingIndicator extends StatelessWidget {
  const AdaptiveLoadingIndicator({
    this.size,
    super.key,
  });

  final double? size;

  @override
  Widget build(BuildContext context) {
    const indicator = CircularProgressIndicator.adaptive();
    if (size == null) return indicator;
    return SizedBox(width: size, height: size, child: indicator);
  }
}

/// Explicit desktop-friendly [Scrollbar] that always shares an attached [ScrollController].
class AdaptiveScrollbar extends StatefulWidget {
  const AdaptiveScrollbar({
    required this.builder,
    this.controller,
    super.key,
  });

  final Widget Function(BuildContext context, ScrollController controller) builder;
  final ScrollController? controller;

  @override
  State<AdaptiveScrollbar> createState() => _AdaptiveScrollbarState();
}

class _AdaptiveScrollbarState extends State<AdaptiveScrollbar> {
  ScrollController? _ownedController;

  ScrollController get _effectiveController =>
      widget.controller ?? (_ownedController ??= ScrollController());

  @override
  void dispose() {
    _ownedController?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final controller = _effectiveController;
    return Scrollbar(
      controller: controller,
      thumbVisibility: isDesktop,
      child: widget.builder(context, controller),
    );
  }
}

/// Focusable container rendering a `2.0dp` high-contrast [AppSemanticColors.focusRing] on focus.
class AdaptiveFocusRing extends StatefulWidget {
  const AdaptiveFocusRing({
    required this.child,
    this.borderRadius = AppRadii.sm,
    this.focusNode,
    super.key,
  });

  final Widget child;
  final double borderRadius;
  final FocusNode? focusNode;

  @override
  State<AdaptiveFocusRing> createState() => _AdaptiveFocusRingState();
}

class _AdaptiveFocusRingState extends State<AdaptiveFocusRing> {
  bool _hasFocus = false;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    return Focus(
      focusNode: widget.focusNode,
      onFocusChange: (focused) {
        if (_hasFocus != focused) {
          setState(() => _hasFocus = focused);
        }
      },
      child: AnimatedContainer(
        duration: AppDurations.resolve(context, AppDurations.instant),
        curve: AppDurations.curve,
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(widget.borderRadius),
          border: _hasFocus
              ? Border.all(color: semantic.focusRing, width: 2.0)
              : Border.all(color: Colors.transparent, width: 2.0),
        ),
        child: widget.child,
      ),
    );
  }
}
