import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Critical `< 50 MB` low-storage banner guaranteeing 100% text message preservation (`US-031`).
class LowStorageBanner extends StatelessWidget {
  const LowStorageBanner({
    required this.health,
    required this.onQuickClearMediaCache,
    this.onRefresh,
    this.onOpenStorageDetails,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final StorageHealthState health;
  final VoidCallback onQuickClearMediaCache;
  final VoidCallback? onRefresh;
  final VoidCallback? onOpenStorageDetails;
  final String locale;

  @override
  Widget build(BuildContext context) {
    if (!health.isLowStorage && health.lastFreedBytes == 0 && health.errorMessage == null) {
      return const SizedBox.shrink();
    }
    final semantic = AppSemanticColors.of(context);
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final minTarget = isDesktop ? AppSpacing.minDesktopTarget : AppSpacing.minTouchTarget;
    final freeMb = health.freeMb.toStringAsFixed(1);
    final reclaimMb = health.reclaimableMb.toStringAsFixed(1);
    final title = L10nKeys.resolveParams(
      L10nKeys.storageLowBannerTitle,
      <String, String>{'freeMb': freeMb},
      locale: locale,
    );
    final keepTextNotice = L10nKeys.resolve(L10nKeys.storageLowKeepTextNotice, locale: locale);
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
        if (!hasReclaimable)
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
        if (hasReclaimable)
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
}
