import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Compact E2EE lock/warning badge used in `ChatRoomAppBar` and `ConversationMasterTile`.
class E2eeBadge extends StatelessWidget {
  const E2eeBadge({
    required this.hasKeyWarning,
    this.locale = L10nKeys.localeVi,
    this.compact = false,
    this.onTap,
    super.key,
  });

  final bool hasKeyWarning;
  final String locale;
  final bool compact;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final bg = hasKeyWarning ? semantic.e2eeWarningContainer : semantic.e2eeVerifiedContainer;
    final fg = hasKeyWarning ? semantic.onE2eeWarningContainer : semantic.onE2eeVerifiedContainer;
    final label = L10nKeys.resolve(L10nKeys.e2eeBadgeLabel, locale: locale);
    final semanticText = hasKeyWarning
        ? L10nKeys.resolve(L10nKeys.e2eeKeyChangeVerifyAction, locale: locale)
        : label;

    final pill = DecoratedBox(
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(AppRadii.pill),
      ),
      child: Padding(
        padding: EdgeInsets.symmetric(
          horizontal: compact ? AppSpacing.xs : AppSpacing.sm,
          vertical: 2,
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Icon(hasKeyWarning ? Icons.gpp_maybe : Icons.lock, size: 12, color: fg),
            if (!compact) ...<Widget>[
              const SizedBox(width: 4),
              Text(
                label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: Theme.of(context).textTheme.labelSmall?.copyWith(
                      color: fg,
                      fontWeight: FontWeight.w700,
                    ),
              ),
            ],
          ],
        ),
      ),
    );

    if (onTap == null) {
      return Semantics(label: semanticText, child: pill);
    }

    return Semantics(
      button: true,
      label: semanticText,
      child: InkWell(
        borderRadius: BorderRadius.circular(AppRadii.pill),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 4),
          child: pill,
        ),
      ),
    );
  }
}

/// High-contrast `[🔒 SFrame]` badge rendered on `GroupCallAppBar` (`12.14:1` on stage surface).
class SframeStageChip extends StatelessWidget {
  const SframeStageChip({
    this.locale = L10nKeys.localeVi,
    this.onTap,
    super.key,
  });

  final String locale;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final label = L10nKeys.resolve(L10nKeys.e2eeSframeBadgeLabel, locale: locale);
    final tooltip = L10nKeys.resolve(L10nKeys.e2eeSframeTooltip, locale: locale);

    final chip = DecoratedBox(
      decoration: BoxDecoration(
        color: semantic.callStageSurface,
        borderRadius: BorderRadius.circular(AppRadii.pill),
        border: Border.all(color: semantic.e2eeStageAccent.withValues(alpha: 0.65)),
      ),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Icon(Icons.lock, size: 12, color: semantic.e2eeStageAccent),
            const SizedBox(width: 3),
            Text(
              label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.labelSmall?.copyWith(
                    color: semantic.e2eeStageAccent,
                    fontWeight: FontWeight.w700,
                  ),
            ),
          ],
        ),
      ),
    );

    return Tooltip(
      message: tooltip,
      child: Semantics(
        button: onTap != null,
        label: tooltip,
        child: onTap == null
            ? chip
            : InkWell(
                borderRadius: BorderRadius.circular(AppRadii.pill),
                onTap: onTap,
                child: chip,
              ),
      ),
    );
  }
}
