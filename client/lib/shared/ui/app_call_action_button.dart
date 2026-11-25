import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Semantic visual roles for circular call stage controls.
enum AppCallActionRole {
  standard,
  active,
  accent,
  positive,
  danger,
}

/// Circular call stage action button with always-visible localized label beneath (`MED-W5-01`).
class AppCallActionButton extends StatelessWidget {
  const AppCallActionButton({
    required this.icon,
    required this.label,
    this.role = AppCallActionRole.standard,
    this.onPressed,
    this.toggled = false,
    this.isDesktop,
    this.tooltip,
    super.key,
  });

  final IconData icon;
  final String label;
  final AppCallActionRole role;
  final VoidCallback? onPressed;
  final bool toggled;
  final bool? isDesktop;
  final String? tooltip;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final textTheme = Theme.of(context).textTheme;
    final desktop = isDesktop ?? (AppBreakpoints.sizeClassOf(context) != WindowSizeClass.compact);
    final diameter = desktop ? 44.0 : AppSpacing.minTouchTarget;
    final maxWidth = desktop ? 72.0 : 60.0;
    final enabled = onPressed != null;
    final (bg, fg, labelColor) = _resolveColors(semantic, enabled);

    final control = ConstrainedBox(
      constraints: BoxConstraints(maxWidth: maxWidth),
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          borderRadius: BorderRadius.circular(AppRadii.md),
          onTap: onPressed,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              AnimatedContainer(
                duration: AppDurations.resolve(context, AppDurations.fast),
                curve: AppDurations.curve,
                width: diameter,
                height: diameter,
                decoration: BoxDecoration(color: bg, shape: BoxShape.circle),
                child: Center(
                  child: Icon(icon, size: 22, color: fg),
                ),
              ),
              const SizedBox(height: AppSpacing.xs),
              Text(
                label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                textAlign: TextAlign.center,
                style: textTheme.labelSmall?.copyWith(color: labelColor),
              ),
            ],
          ),
        ),
      ),
    );

    return Semantics(
      button: true,
      toggled: toggled,
      enabled: enabled,
      label: label,
      child: Tooltip(
        message: tooltip ?? label,
        child: control,
      ),
    );
  }

  (Color, Color, Color) _resolveColors(AppSemanticColors semantic, bool enabled) {
    if (!enabled) {
      return (
        semantic.onCallScrim.withValues(alpha: 0.08),
        semantic.onCallScrim.withValues(alpha: 0.38),
        semantic.onCallScrim.withValues(alpha: 0.38),
      );
    }
    final labelColor = semantic.onCallScrim.withValues(alpha: 0.9);
    return switch (role) {
      AppCallActionRole.standard => (semantic.callControlSurface, semantic.onCallScrim, labelColor),
      AppCallActionRole.active => (
          semantic.callControlActiveSurface,
          semantic.onCallControlActive,
          labelColor,
        ),
      AppCallActionRole.accent => (
          semantic.screenShareAccent,
          semantic.onScreenShareAccent,
          labelColor,
        ),
      AppCallActionRole.positive => (
          semantic.activeSpeakerRing,
          semantic.callStageSurface,
          labelColor,
        ),
      AppCallActionRole.danger => (
          semantic.callDangerSurface,
          semantic.onCallDanger,
          labelColor,
        ),
    };
  }
}

/// Floating dark call dock sized so 5 P2P buttons fit on one row at `390px` (`MED-W5-01`).
class AppCallControlDock extends StatelessWidget {
  const AppCallControlDock({
    this.children,
    this.child,
    this.padding,
    super.key,
  }) : assert(
          (children != null) != (child != null),
          'Provide exactly one of children or child to AppCallControlDock.',
        );

  final List<Widget>? children;
  final Widget? child;
  final EdgeInsetsGeometry? padding;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final isCompact = AppBreakpoints.sizeClassOf(context) == WindowSizeClass.compact;
    final resolvedPadding = padding ??
        (isCompact
            ? const EdgeInsets.symmetric(horizontal: AppSpacing.md, vertical: 10)
            : const EdgeInsets.symmetric(horizontal: AppSpacing.lg, vertical: AppSpacing.md));

    final content = child ??
        Wrap(
          alignment: WrapAlignment.center,
          spacing: isCompact ? AppSpacing.sm : AppSpacing.md,
          runSpacing: 10,
          children: children!,
        );

    return DecoratedBox(
      decoration: BoxDecoration(
        color: semantic.callDockSurface,
        borderRadius: BorderRadius.circular(28),
        border: Border.all(color: semantic.onCallScrim.withValues(alpha: 0.12)),
      ),
      child: Padding(
        padding: resolvedPadding,
        child: content,
      ),
    );
  }
}
