import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Unified empty/welcome state primitive supporting standard surfaces and dark call stages.
class AppEmptyState extends StatelessWidget {
  const AppEmptyState({
    required this.title,
    this.icon,
    this.customLeading,
    this.description,
    this.primaryAction,
    this.secondaryAction,
    this.compact = false,
    this.onDarkStage = false,
    super.key,
  });

  final String title;
  final IconData? icon;
  final Widget? customLeading;
  final String? description;
  final Widget? primaryAction;
  final Widget? secondaryAction;
  final bool compact;
  final bool onDarkStage;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final semantic = AppSemanticColors.of(context);
    final textTheme = Theme.of(context).textTheme;
    final titleColor = onDarkStage ? semantic.onCallScrim : colors.onSurface;
    final descColor =
        onDarkStage ? semantic.onCallScrim.withValues(alpha: 0.78) : colors.onSurfaceVariant;

    final content = Column(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        if (customLeading != null)
          customLeading!
        else if (icon != null)
          _TonalIconBadge(
            icon: icon!,
            size: compact ? 56 : 72,
            iconSize: compact ? 26 : 32,
            backgroundColor: onDarkStage
                ? semantic.onCallScrim.withValues(alpha: 0.12)
                : colors.secondaryContainer.withValues(alpha: 0.72),
            foregroundColor: onDarkStage ? semantic.onCallScrim : colors.onSecondaryContainer,
          ),
        if (customLeading != null || icon != null)
          SizedBox(height: compact ? AppSpacing.md : AppSpacing.lg),
        Text(
          title,
          textAlign: TextAlign.center,
          style: (compact ? textTheme.titleSmall : textTheme.titleMedium)?.copyWith(
            color: titleColor,
          ),
        ),
        if (description != null && description!.isNotEmpty) ...<Widget>[
          const SizedBox(height: AppSpacing.sm),
          Text(
            description!,
            textAlign: TextAlign.center,
            style: textTheme.bodyMedium?.copyWith(color: descColor),
          ),
        ],
        if (primaryAction != null || secondaryAction != null) ...<Widget>[
          SizedBox(height: compact ? AppSpacing.md : AppSpacing.lg),
          Wrap(
            alignment: WrapAlignment.center,
            spacing: AppSpacing.sm,
            runSpacing: AppSpacing.sm,
            children: <Widget>[
              if (primaryAction != null) primaryAction!,
              if (secondaryAction != null) secondaryAction!,
            ],
          ),
        ],
      ],
    );

    final padding = EdgeInsets.all(compact ? AppSpacing.lg : AppSpacing.xxl);
    final boxed = onDarkStage
        ? DecoratedBox(
            decoration: BoxDecoration(
              color: semantic.callTileSurface,
              borderRadius: BorderRadius.circular(AppSpacing.xl),
              border: Border.all(color: semantic.onCallScrim.withValues(alpha: 0.12)),
            ),
            child: Padding(padding: padding, child: content),
          )
        : Padding(padding: padding, child: content);

    return Center(
      child: SingleChildScrollView(
        child: ConstrainedBox(
          constraints: BoxConstraints(maxWidth: compact ? 340 : 420),
          child: boxed,
        ),
      ),
    );
  }
}

/// Unified recoverable error state with explicit retry action for normal or dark call stages.
class AppErrorState extends StatelessWidget {
  const AppErrorState({
    required this.message,
    required this.retryLabel,
    required this.onRetry,
    this.title,
    this.secondaryAction,
    this.compact = false,
    this.onDarkStage = false,
    super.key,
  });

  final String message;
  final String retryLabel;
  final VoidCallback onRetry;
  final String? title;
  final Widget? secondaryAction;
  final bool compact;
  final bool onDarkStage;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final semantic = AppSemanticColors.of(context);
    final badge = _TonalIconBadge(
      icon: Icons.error_outline_rounded,
      size: compact ? 56 : 72,
      iconSize: compact ? 26 : 32,
      backgroundColor:
          onDarkStage ? semantic.callDangerSurface.withValues(alpha: 0.24) : colors.errorContainer,
      foregroundColor: onDarkStage ? semantic.onCallDanger : colors.onErrorContainer,
    );

    return AppEmptyState(
      customLeading: badge,
      title: title ?? message,
      description: title != null ? message : null,
      primaryAction: FilledButton.icon(
        onPressed: onRetry,
        icon: const Icon(Icons.refresh, size: 18),
        label: Text(retryLabel),
      ),
      secondaryAction: secondaryAction,
      compact: compact,
      onDarkStage: onDarkStage,
    );
  }
}

class _TonalIconBadge extends StatelessWidget {
  const _TonalIconBadge({
    required this.icon,
    required this.size,
    required this.iconSize,
    required this.backgroundColor,
    required this.foregroundColor,
  });

  final IconData icon;
  final double size;
  final double iconSize;
  final Color backgroundColor;
  final Color foregroundColor;

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      width: size,
      height: size,
      child: DecoratedBox(
        decoration: BoxDecoration(color: backgroundColor, shape: BoxShape.circle),
        child: Center(
          child: Icon(icon, size: iconSize, color: foregroundColor),
        ),
      ),
    );
  }
}
