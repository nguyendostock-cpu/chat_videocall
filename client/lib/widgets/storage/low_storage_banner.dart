import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// 3-tier storage warning & critical (`< 200 MB` / `< 50 MB`) banner guaranteeing 100% text
/// message preservation (`US-031`, `S-Phase 1`).
class LowStorageBanner extends StatelessWidget {
  const LowStorageBanner({
    required this.health,
    required this.onQuickClearMediaCache,
    this.onOpenCleanupConsent,
    this.onRefresh,
    this.onOpenStorageDetails,
    this.onDismissInfo,
    this.compactMode = false,
    this.showWarningTier = false,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final StorageHealthState health;
  final VoidCallback onQuickClearMediaCache;
  final VoidCallback? onOpenCleanupConsent;
  final VoidCallback? onRefresh;
  final VoidCallback? onOpenStorageDetails;
  final VoidCallback? onDismissInfo;
  final bool compactMode;
  final bool showWarningTier;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final level = health.effectiveAlertLevel;
    final isCritical = health.isLowStorage || level == StorageAlertLevel.critical;
    final isWarning = showWarningTier && !isCritical && level == StorageAlertLevel.warning;
    final hasLegacyNotice =
        !showWarningTier && (health.lastFreedBytes > 0 || health.errorMessage != null);

    if (!isCritical && !isWarning && !hasLegacyNotice) {
      return const SizedBox.shrink();
    }
    if (compactMode) {
      return _buildCompactStrip(context, isWarning: isWarning);
    }
    if (isWarning) {
      return _buildWarningBanner(context);
    }
    return _buildCriticalBanner(context);
  }

  Widget _buildCompactStrip(BuildContext context, {required bool isWarning}) {
    final semantic = AppSemanticColors.of(context);
    final textTheme = Theme.of(context).textTheme;
    final bg = isWarning ? semantic.warningContainer : semantic.storageCriticalContainer;
    final fg = isWarning ? semantic.onWarningContainer : semantic.onStorageCriticalContainer;
    final compactText = L10nKeys.resolveParams(
      isWarning ? L10nStorageMessages.alertWarningTitle : L10nStorageMessages.alertCriticalCompact,
      <String, String>{'freeSize': formatFileSize(health.freeBytes)},
      locale: locale,
    );
    final actionCallback = onOpenCleanupConsent ?? onQuickClearMediaCache;
    return Semantics(
      liveRegion: true,
      container: true,
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: bg,
          border: Border(
            bottom: BorderSide(color: fg.withValues(alpha: 0.24)),
          ),
        ),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: AppSpacing.md, vertical: AppSpacing.xs),
          child: Row(
            children: <Widget>[
              Icon(
                isWarning ? Icons.warning_amber_rounded : Icons.storage_outlined,
                size: 16,
                color: fg,
              ),
              const SizedBox(width: AppSpacing.xs),
              Expanded(
                child: Text(
                  compactText,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: textTheme.labelMedium?.copyWith(
                    color: fg,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              const SizedBox(width: AppSpacing.xs),
              ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 168),
                child: TextButton(
                  onPressed: health.isClearing ? null : actionCallback,
                  style: TextButton.styleFrom(
                    foregroundColor: fg,
                    padding: const EdgeInsets.symmetric(horizontal: AppSpacing.sm),
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    visualDensity: VisualDensity.compact,
                  ),
                  child: Text(
                    L10nKeys.resolve(
                      isWarning
                          ? L10nStorageMessages.alertActionReviewAndFree
                          : L10nStorageMessages.alertActionChooseItems,
                      locale: locale,
                    ),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildWarningBanner(BuildContext context) {
    final minTarget = AppBreakpoints.isDesktopContext(context)
        ? AppSpacing.minDesktopTarget
        : AppSpacing.minTouchTarget;
    final title = L10nKeys.resolveParams(
      L10nStorageMessages.alertWarningTitle,
      <String, String>{'freeSize': formatFileSize(health.freeBytes)},
      locale: locale,
    );
    final body = _appendFallbackNotice(
      L10nKeys.resolve(L10nStorageMessages.alertWarningBody, locale: locale),
    );
    return AppNoticeBanner(
      title: title,
      message: body,
      tone: AppNoticeTone.warning,
      variant: AppNoticeVariant.topStrip,
      liveRegion: true,
      actions: <Widget>[
        ConstrainedBox(
          constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
          child: FilledButton.icon(
            onPressed: health.isClearing ? null : (onOpenCleanupConsent ?? onQuickClearMediaCache),
            icon: health.isClearing
                ? const AdaptiveLoadingIndicator(size: 16)
                : const Icon(Icons.tune, size: 18),
            label: Text(
              L10nKeys.resolve(L10nStorageMessages.alertActionReviewAndFree, locale: locale),
            ),
          ),
        ),
        if (onOpenStorageDetails != null)
          ConstrainedBox(
            constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
            child: OutlinedButton(
              onPressed: onOpenStorageDetails,
              child: Text(L10nKeys.resolve(L10nKeys.storageSecurityTitle, locale: locale)),
            ),
          ),
      ],
    );
  }

  Widget _buildCriticalBanner(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final minTarget = AppBreakpoints.isDesktopContext(context)
        ? AppSpacing.minDesktopTarget
        : AppSpacing.minTouchTarget;
    final freeMb = health.freeMb.toStringAsFixed(1);
    final reclaimMb = health.reclaimableMb.toStringAsFixed(1);
    final title = L10nKeys.resolveParams(
      L10nKeys.storageLowBannerTitle,
      <String, String>{'freeMb': freeMb},
      locale: locale,
    );
    final keepTextNotice = _appendFallbackNotice(
      L10nKeys.resolve(L10nKeys.storageLowKeepTextNotice, locale: locale),
    );
    final hasReclaimable = health.reclaimableMediaBytes > 0;
    final noticeStyle = Theme.of(context).textTheme.bodySmall?.copyWith(
          color: semantic.onStorageCriticalContainer,
        );

    return AppNoticeBanner(
      title: title,
      message: keepTextNotice,
      tone: AppNoticeTone.storageCritical,
      variant: AppNoticeVariant.topStrip,
      liveRegion: true,
      actions: <Widget>[
        if (!hasReclaimable && onOpenCleanupConsent == null)
          SizedBox(
            width: double.infinity,
            child: Text(
              L10nKeys.resolve(L10nKeys.storageLowCacheEmptyHint, locale: locale),
              style: noticeStyle,
            ),
          ),
        if (health.errorMessage != null)
          SizedBox(
            width: double.infinity,
            child: Text(
              health.errorMessage!,
              style: noticeStyle?.copyWith(fontWeight: FontWeight.w600),
            ),
          ),
        if (onOpenCleanupConsent != null)
          ConstrainedBox(
            constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
            child: FilledButton.icon(
              onPressed: health.isClearing ? null : onOpenCleanupConsent,
              icon: health.isClearing
                  ? const AdaptiveLoadingIndicator(size: 16)
                  : const Icon(Icons.tune, size: 18),
              label: Text(
                L10nKeys.resolve(L10nStorageMessages.alertActionChooseItems, locale: locale),
              ),
            ),
          )
        else if (hasReclaimable)
          ConstrainedBox(
            constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
            child: FilledButton.icon(
              onPressed: health.isClearing ? null : onQuickClearMediaCache,
              icon: health.isClearing
                  ? const AdaptiveLoadingIndicator(size: 16)
                  : const Icon(Icons.cleaning_services, size: 18),
              label: Text(
                L10nKeys.resolveParams(
                  L10nKeys.storageLowClearCacheAction,
                  <String, String>{'reclaimMb': reclaimMb},
                  locale: locale,
                ),
              ),
            ),
          )
        else if (onRefresh != null)
          ConstrainedBox(
            constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
            child: OutlinedButton.icon(
              onPressed: health.isLoading ? null : onRefresh,
              icon: const Icon(Icons.refresh, size: 18),
              label: Text(L10nKeys.resolve(L10nKeys.callActionRefresh, locale: locale)),
            ),
          ),
        if (onOpenStorageDetails != null)
          ConstrainedBox(
            constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
            child: OutlinedButton(
              onPressed: onOpenStorageDetails,
              child: Text(L10nKeys.resolve(L10nKeys.storageSecurityTitle, locale: locale)),
            ),
          ),
      ],
    );
  }

  String _appendFallbackNotice(String baseMessage) {
    if (!health.isFallbackProbe) return baseMessage;
    final fallback = L10nKeys.resolve(L10nStorageMessages.probeFallbackNotice, locale: locale);
    return '$baseMessage $fallback';
  }
}
