import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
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

    return Semantics(
      liveRegion: true,
      container: true,
      label: '$title $keepTextNotice',
      child: ColoredBox(
        color: semantic.storageCriticalContainer,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: AppSpacing.lg, vertical: AppSpacing.sm),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Icon(Icons.storage, color: semantic.onStorageCriticalContainer, size: 20),
                  const SizedBox(width: AppSpacing.sm),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Text(
                          title,
                          style: Theme.of(context).textTheme.titleSmall?.copyWith(
                            color: semantic.onStorageCriticalContainer,
                            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                          ),
                        ),
                        const SizedBox(height: 2),
                        Text(
                          keepTextNotice,
                          style: Theme.of(context).textTheme.bodySmall?.copyWith(
                                color: semantic.onStorageCriticalContainer,
                              ),
                        ),
                        if (!hasReclaimable)
                          Padding(
                            padding: const EdgeInsets.only(top: 4),
                            child: Text(
                              L10nKeys.resolve(L10nKeys.storageLowCacheEmptyHint, locale: locale),
                              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                                    color: semantic.onStorageCriticalContainer,
                                  ),
                            ),
                          ),
                        if (health.errorMessage != null)
                          Padding(
                            padding: const EdgeInsets.only(top: 4),
                            child: Text(
                              health.errorMessage!,
                              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                                    color: semantic.onStorageCriticalContainer,
                                    fontWeight: FontWeight.w600,
                                  ),
                            ),
                          ),
                      ],
                    ),
                  ),
                ],
              ),
              const SizedBox(height: AppSpacing.sm),
              Wrap(
                spacing: AppSpacing.sm,
                runSpacing: AppSpacing.sm,
                children: <Widget>[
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
                        child: Text(
                          L10nKeys.resolve(L10nKeys.storageSecurityTitle, locale: locale),
                        ),
                      ),
                    ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}
