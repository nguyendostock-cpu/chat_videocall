import 'dart:async';

import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_notice_banner.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';
import 'package:go_router/go_router.dart';

/// 3-tier storage warning & critical (`< 200 MB` / `< 50 MB`) banner guaranteeing 100% text
/// message preservation (`US-031`, `S-Phase 1 & 2`).
class LowStorageBanner extends StatelessWidget {
  const LowStorageBanner({
    required this.health,
    required this.onQuickClearMediaCache,
    this.onOpenCleanupConsent,
    this.onRefresh,
    this.onOpenStorageDetails,
    this.onOpenStorageManagement,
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
  final VoidCallback? onOpenStorageManagement;
  final VoidCallback? onDismissInfo;
  final bool compactMode;
  final bool showWarningTier;
  final String locale;

  String _t(String key) => L10nKeys.resolve(key, locale: locale);
  String _tp(String key, String p, String v) =>
      L10nKeys.resolveParams(key, <String, String>{p: v}, locale: locale);

  @override
  Widget build(BuildContext context) {
    final level = health.effectiveAlertLevel;
    final isCritical = health.isLowStorage || level == StorageAlertLevel.critical;
    final isWarning = showWarningTier && !isCritical && level == StorageAlertLevel.warning;
    final legacy = !showWarningTier && (health.lastFreedBytes > 0 || health.errorMessage != null);

    if (!isCritical && !isWarning && !legacy) return const SizedBox.shrink();
    if (compactMode) return _buildCompactStrip(context, isWarning: isWarning);
    if (isWarning) return _buildWarningBanner(context);
    return _buildCriticalBanner(context);
  }

  VoidCallback? _resolveManagementAction(BuildContext context) {
    if (onOpenStorageManagement != null) return onOpenStorageManagement;
    final router = GoRouter.maybeOf(context);
    if (router == null || currentRouterUri(router).path == AppRoutes.storageManagement) return null;
    return () => unawaited(router.push(AppRoutes.storageManagement));
  }

  double _minTarget(BuildContext context) => AppBreakpoints.isDesktopContext(context)
      ? AppSpacing.minDesktopTarget
      : AppSpacing.minTouchTarget;

  Widget _box(double min, Widget child) => ConstrainedBox(
        constraints: BoxConstraints(minWidth: min, minHeight: min),
        child: child,
      );

  Widget _filledBtn(double min, VoidCallback? onPressed, IconData icon, String label) => _box(
        min,
        FilledButton.icon(
          onPressed: health.isClearing ? null : onPressed,
          icon: health.isClearing ? const AdaptiveLoadingIndicator(size: 16) : Icon(icon, size: 18),
          label: Text(label),
        ),
      );

  List<Widget> _buildNavButtons(BuildContext context, double min) {
    final manage = _resolveManagementAction(context);
    return <Widget>[
      if (manage != null)
        _box(
          min,
          OutlinedButton(
            onPressed: manage,
            child: Text(_t(L10nStorageMessages.dashboardNavShort)),
          ),
        ),
      if (onOpenStorageDetails != null)
        _box(
          min,
          OutlinedButton(
            onPressed: onOpenStorageDetails,
            child: Text(_t(L10nKeys.storageSecurityTitle)),
          ),
        ),
    ];
  }

  Widget _buildCompactStrip(BuildContext context, {required bool isWarning}) {
    final semantic = AppSemanticColors.of(context);
    final bg = isWarning ? semantic.warningContainer : semantic.storageCriticalContainer;
    final fg = isWarning ? semantic.onWarningContainer : semantic.onStorageCriticalContainer;
    final compactText = _tp(
      isWarning ? L10nStorageMessages.alertWarningTitle : L10nStorageMessages.alertCriticalCompact,
      'freeSize',
      formatFileSize(health.freeBytes),
    );
    final ctaKey = isWarning
        ? L10nStorageMessages.alertActionReviewAndFree
        : L10nStorageMessages.alertActionChooseItems;
    return Semantics(
      liveRegion: true,
      container: true,
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: bg,
          border: Border(bottom: BorderSide(color: fg.withValues(alpha: 0.24))),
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
                  style: Theme.of(context)
                      .textTheme
                      .labelMedium
                      ?.copyWith(color: fg, fontWeight: FontWeight.w600),
                ),
              ),
              const SizedBox(width: AppSpacing.xs),
              ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 168),
                child: TextButton(
                  onPressed:
                      health.isClearing ? null : (onOpenCleanupConsent ?? onQuickClearMediaCache),
                  style: TextButton.styleFrom(
                    foregroundColor: fg,
                    padding: const EdgeInsets.symmetric(horizontal: AppSpacing.sm),
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    visualDensity: VisualDensity.compact,
                  ),
                  child: Text(_t(ctaKey), maxLines: 1, overflow: TextOverflow.ellipsis),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildWarningBanner(BuildContext context) {
    final min = _minTarget(context);
    return AppNoticeBanner(
      title:
          _tp(L10nStorageMessages.alertWarningTitle, 'freeSize', formatFileSize(health.freeBytes)),
      message: _appendFallback(_t(L10nStorageMessages.alertWarningBody)),
      tone: AppNoticeTone.warning,
      variant: AppNoticeVariant.topStrip,
      liveRegion: true,
      actions: <Widget>[
        _filledBtn(
          min,
          onOpenCleanupConsent ?? onQuickClearMediaCache,
          Icons.tune,
          _t(L10nStorageMessages.alertActionReviewAndFree),
        ),
        ..._buildNavButtons(context, min),
      ],
    );
  }

  Widget _buildCriticalBanner(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final min = _minTarget(context);
    final hasRec = health.reclaimableMediaBytes > 0;
    final style =
        Theme.of(context).textTheme.bodySmall?.copyWith(color: semantic.onStorageCriticalContainer);
    final clearLbl = _tp(
      L10nKeys.storageLowClearCacheAction,
      'reclaimMb',
      health.reclaimableMb.toStringAsFixed(1),
    );

    return AppNoticeBanner(
      title: _tp(L10nKeys.storageLowBannerTitle, 'freeMb', health.freeMb.toStringAsFixed(1)),
      message: _appendFallback(_t(L10nKeys.storageLowKeepTextNotice)),
      tone: AppNoticeTone.storageCritical,
      variant: AppNoticeVariant.topStrip,
      liveRegion: true,
      actions: <Widget>[
        if (!hasRec && onOpenCleanupConsent == null)
          SizedBox(
            width: double.infinity,
            child: Text(_t(L10nKeys.storageLowCacheEmptyHint), style: style),
          ),
        if (health.errorMessage != null)
          SizedBox(
            width: double.infinity,
            child: Text(health.errorMessage!, style: style?.copyWith(fontWeight: FontWeight.w600)),
          ),
        if (onOpenCleanupConsent != null)
          _filledBtn(
            min,
            onOpenCleanupConsent,
            Icons.tune,
            _t(L10nStorageMessages.alertActionChooseItems),
          )
        else if (hasRec)
          _filledBtn(min, onQuickClearMediaCache, Icons.cleaning_services, clearLbl)
        else if (onRefresh != null)
          _box(
            min,
            OutlinedButton.icon(
              onPressed: health.isLoading ? null : onRefresh,
              icon: const Icon(Icons.refresh, size: 18),
              label: Text(_t(L10nKeys.callActionRefresh)),
            ),
          ),
        ..._buildNavButtons(context, min),
      ],
    );
  }

  String _appendFallback(String baseMessage) {
    if (!health.isFallbackProbe) return baseMessage;
    return '$baseMessage ${_t(L10nStorageMessages.probeFallbackNotice)}';
  }
}
