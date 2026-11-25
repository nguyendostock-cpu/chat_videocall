import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Semantic tone variants for [AppNoticeBanner].
enum AppNoticeTone {
  info,
  warning,
  error,
  success,
  e2ee,
  storageCritical,
  callStage,
}

/// Surface layout variants for [AppNoticeBanner].
enum AppNoticeVariant {
  inlineCard,
  topStrip,
}

/// Unified tonal notice banner replacing fragmented MaterialBanners and ad-hoc strips.
class AppNoticeBanner extends StatelessWidget {
  const AppNoticeBanner({
    required this.message,
    this.title,
    this.tone = AppNoticeTone.info,
    this.variant = AppNoticeVariant.inlineCard,
    this.icon,
    this.isLoading = false,
    this.actions = const <Widget>[],
    this.onDismiss,
    this.dismissTooltip,
    this.liveRegion = false,
    super.key,
  });

  final String message;
  final String? title;
  final AppNoticeTone tone;
  final AppNoticeVariant variant;
  final IconData? icon;
  final bool isLoading;
  final List<Widget> actions;
  final VoidCallback? onDismiss;
  final String? dismissTooltip;
  final bool liveRegion;

  @override
  Widget build(BuildContext context) {
    final palette = _resolvePalette(context);
    final textTheme = Theme.of(context).textTheme;
    final decoration = _buildDecoration(palette);
    final padding = variant == AppNoticeVariant.topStrip
        ? const EdgeInsets.symmetric(horizontal: AppSpacing.lg, vertical: AppSpacing.sm)
        : const EdgeInsets.all(AppSpacing.md);

    final banner = DecoratedBox(
      decoration: decoration,
      child: Padding(
        padding: padding,
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Padding(
              padding: const EdgeInsets.only(top: 1),
              child: _buildLeading(context, palette),
            ),
            const SizedBox(width: AppSpacing.sm),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  if (title != null && title!.isNotEmpty) ...<Widget>[
                    Text(
                      title!,
                      style: textTheme.titleSmall?.copyWith(color: palette.foreground),
                    ),
                    const SizedBox(height: 2),
                  ],
                  Text(
                    message,
                    style: textTheme.bodySmall?.copyWith(color: palette.foreground),
                  ),
                  if (actions.isNotEmpty) ...<Widget>[
                    const SizedBox(height: AppSpacing.sm),
                    Wrap(
                      spacing: AppSpacing.sm,
                      runSpacing: AppSpacing.xs,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: actions,
                    ),
                  ],
                ],
              ),
            ),
            if (onDismiss != null) ...<Widget>[
              const SizedBox(width: AppSpacing.xs),
              IconButton(
                onPressed: onDismiss,
                tooltip: dismissTooltip,
                visualDensity: VisualDensity.compact,
                icon: Icon(Icons.close, size: 18, color: palette.foreground),
              ),
            ],
          ],
        ),
      ),
    );

    if (!liveRegion) return banner;
    return Semantics(
      liveRegion: true,
      container: true,
      child: banner,
    );
  }

  Widget _buildLeading(BuildContext context, _NoticePalette palette) {
    if (isLoading) {
      if (MediaQuery.disableAnimationsOf(context)) {
        return Icon(Icons.sync, size: 18, color: palette.foreground);
      }
      return ProgressIndicatorTheme(
        data: ProgressIndicatorThemeData(color: palette.foreground),
        child: const AdaptiveLoadingIndicator(size: 16),
      );
    }
    return Icon(icon ?? palette.defaultIcon, size: 20, color: palette.foreground);
  }

  BoxDecoration _buildDecoration(_NoticePalette palette) {
    if (variant == AppNoticeVariant.topStrip) {
      return BoxDecoration(
        color: palette.background,
        border: Border(bottom: BorderSide(color: palette.border)),
      );
    }
    return BoxDecoration(
      color: palette.background,
      borderRadius: BorderRadius.circular(AppRadii.md),
      border: Border.all(color: palette.border),
    );
  }

  _NoticePalette _resolvePalette(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final semantic = AppSemanticColors.of(context);
    return switch (tone) {
      AppNoticeTone.info => _NoticePalette(
          background: colors.primaryContainer,
          foreground: colors.onPrimaryContainer,
          border: colors.primary.withValues(alpha: 0.25),
          defaultIcon: Icons.info_outline,
        ),
      AppNoticeTone.warning => _NoticePalette(
          background: semantic.warningContainer,
          foreground: semantic.onWarningContainer,
          border: semantic.onWarningContainer.withValues(alpha: 0.22),
          defaultIcon: Icons.warning_amber_rounded,
        ),
      AppNoticeTone.error => _NoticePalette(
          background: colors.errorContainer,
          foreground: colors.onErrorContainer,
          border: colors.error.withValues(alpha: 0.28),
          defaultIcon: Icons.error_outline,
        ),
      AppNoticeTone.success => _NoticePalette(
          background: semantic.successContainer,
          foreground: semantic.onSuccessContainer,
          border: semantic.onSuccessContainer.withValues(alpha: 0.22),
          defaultIcon: Icons.check_circle_outline,
        ),
      AppNoticeTone.e2ee => _NoticePalette(
          background: semantic.e2eeWarningContainer,
          foreground: semantic.onE2eeWarningContainer,
          border: semantic.onE2eeWarningContainer.withValues(alpha: 0.24),
          defaultIcon: Icons.gpp_maybe_outlined,
        ),
      AppNoticeTone.storageCritical => _NoticePalette(
          background: semantic.storageCriticalContainer,
          foreground: semantic.onStorageCriticalContainer,
          border: semantic.onStorageCriticalContainer.withValues(alpha: 0.24),
          defaultIcon: Icons.storage_outlined,
        ),
      AppNoticeTone.callStage => _NoticePalette(
          background: semantic.callTileSurface,
          foreground: semantic.onCallScrim,
          border: semantic.onCallScrim.withValues(alpha: 0.14),
          defaultIcon: Icons.wifi_tethering_error_rounded,
        ),
    };
  }
}

class _NoticePalette {
  const _NoticePalette({
    required this.background,
    required this.foreground,
    required this.border,
    required this.defaultIcon,
  });

  final Color background;
  final Color foreground;
  final Color border;
  final IconData defaultIcon;
}
