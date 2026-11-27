import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

const Key kStorageBreakdownBarKey = Key('storage_breakdown_stacked_bar');
const Key kStorageProbeSourceKey = Key('storage_breakdown_probe_source');

/// 6-group semantic stacked bar, `tabularFigures` legend, 14-day TTL badges, and probe source.
class StorageBreakdownCard extends StatelessWidget {
  const StorageBreakdownCard({
    required this.breakdown,
    this.isLoading = false,
    this.errorMessage,
    this.onRetry,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final StorageBreakdown? breakdown;
  final bool isLoading;
  final String? errorMessage;
  final VoidCallback? onRetry;
  final String locale;

  String _t(String key) => L10nKeys.resolve(key, locale: locale);

  String _tp(String key, Map<String, String> params) =>
      L10nKeys.resolveParams(key, params, locale: locale);

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.lg),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Row(
              children: <Widget>[
                Icon(Icons.pie_chart_outline, size: 20, color: colors.primary),
                const SizedBox(width: AppSpacing.sm),
                Expanded(
                  child: Text(
                    _t(L10nStorageMessages.breakdownTitle),
                    style: theme.textTheme.titleMedium,
                  ),
                ),
                if (isLoading) const AdaptiveLoadingIndicator(size: 16),
              ],
            ),
            const SizedBox(height: AppSpacing.md),
            if (breakdown == null && isLoading)
              const Padding(
                padding: EdgeInsets.symmetric(vertical: AppSpacing.lg),
                child: Center(child: AdaptiveLoadingIndicator()),
              )
            else if (breakdown == null && errorMessage != null)
              _buildErrorState(context)
            else if (breakdown == null)
              Text(
                _t(L10nStorageMessages.breakdownEmpty),
                style: theme.textTheme.bodyMedium?.copyWith(color: colors.onSurfaceVariant),
              )
            else
              _buildPopulated(context, breakdown!),
          ],
        ),
      ),
    );
  }

  Widget _buildErrorState(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Text(
          errorMessage ?? _t(L10nStorageMessages.breakdownError),
          style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                color: Theme.of(context).colorScheme.error,
              ),
        ),
        if (onRetry != null) ...<Widget>[
          const SizedBox(height: AppSpacing.sm),
          OutlinedButton.icon(
            onPressed: onRetry,
            icon: const Icon(Icons.refresh, size: 18),
            label: Text(_t(L10nStorageMessages.actionRetry)),
          ),
        ],
      ],
    );
  }

  Widget _buildPopulated(BuildContext context, StorageBreakdown data) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final semantic = AppSemanticColors.of(context);
    final segments = <(String, int, Color)>[
      (_t(L10nStorageMessages.groupSqlite), data.sqliteTotalBytes, colors.primary),
      (_t(L10nStorageMessages.groupImages), data.imagesBytes, semantic.transferAccent),
      (_t(L10nStorageMessages.groupVideos), data.videosBytes, semantic.screenShareAccent),
      (_t(L10nStorageMessages.groupAudio), data.audioBytes, semantic.activeSpeakerText),
      (_t(L10nStorageMessages.groupDocuments), data.documentsBytes, colors.tertiary),
      (_t(L10nStorageMessages.groupTempOrphans), data.tempAndThumbnailsBytes, colors.error),
    ];
    final active = segments.where((s) => s.$2 > 0).toList(growable: false);
    const tabular = <FontFeature>[FontFeature.tabularFigures()];

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Wrap(
          alignment: WrapAlignment.spaceBetween,
          spacing: AppSpacing.sm,
          runSpacing: AppSpacing.xs,
          children: <Widget>[
            Text(
              _tp(L10nStorageMessages.breakdownAppUsed, <String, String>{
                'used': formatFileSize(data.totalAppBytes),
                'free': formatFileSize(data.availableBytes),
              }),
              style: theme.textTheme.bodyMedium?.copyWith(fontFeatures: tabular),
            ),
            Text(
              _tp(L10nStorageMessages.breakdownProbeSource, <String, String>{
                'source': data.probeSource,
              }),
              key: kStorageProbeSourceKey,
              style: theme.textTheme.labelMedium?.copyWith(color: colors.onSurfaceVariant),
            ),
          ],
        ),
        if (data.isFallbackProbe) ...<Widget>[
          const SizedBox(height: AppSpacing.xs),
          Text(
            _t(L10nStorageMessages.probeFallbackNotice),
            style: theme.textTheme.bodySmall?.copyWith(color: colors.onSurfaceVariant),
          ),
        ],
        const SizedBox(height: AppSpacing.md),
        ClipRRect(
          key: kStorageBreakdownBarKey,
          borderRadius: BorderRadius.circular(AppRadii.pill),
          child: SizedBox(
            height: 12,
            child: active.isEmpty
                ? ColoredBox(color: colors.surfaceContainerHighest)
                : Row(
                    children: active
                        .map(
                          (s) => Expanded(
                            flex: s.$2,
                            child: ColoredBox(color: s.$3, child: const SizedBox.expand()),
                          ),
                        )
                        .toList(growable: false),
                  ),
          ),
        ),
        const SizedBox(height: AppSpacing.md),
        Wrap(
          spacing: AppSpacing.lg,
          runSpacing: AppSpacing.sm,
          children: segments
              .map(
                (seg) => Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    SizedBox(
                      width: 10,
                      height: 10,
                      child: DecoratedBox(
                        decoration: BoxDecoration(color: seg.$3, shape: BoxShape.circle),
                      ),
                    ),
                    const SizedBox(width: AppSpacing.xs),
                    Text('${seg.$1}: ', style: theme.textTheme.bodySmall),
                    Text(
                      formatFileSize(seg.$2),
                      style: theme.textTheme.bodySmall?.copyWith(
                        fontWeight: FontWeight.w600,
                        fontFeatures: tabular,
                      ),
                    ),
                  ],
                ),
              )
              .toList(growable: false),
        ),
        const SizedBox(height: AppSpacing.md),
        Wrap(
          spacing: AppSpacing.sm,
          runSpacing: AppSpacing.sm,
          children: <Widget>[
            _ttlBadge(
              theme,
              Icons.cloud_download_outlined,
              _tp(L10nStorageMessages.badgeRecoverable14d, <String, String>{
                'size': formatFileSize(data.recoverableUnder14dBytes),
              }),
              semantic.e2eeVerifiedContainer,
              semantic.onE2eeVerifiedContainer,
            ),
            _ttlBadge(
              theme,
              Icons.warning_amber_rounded,
              _tp(L10nStorageMessages.badgeLocalOnly14d, <String, String>{
                'size': formatFileSize(data.localOnlyOver14dBytes),
              }),
              semantic.warningContainer,
              semantic.onWarningContainer,
            ),
          ],
        ),
      ],
    );
  }

  Widget _ttlBadge(ThemeData theme, IconData icon, String label, Color bg, Color fg) {
    return DecoratedBox(
      decoration: BoxDecoration(color: bg, borderRadius: BorderRadius.circular(AppRadii.sm)),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: AppSpacing.sm, vertical: AppSpacing.xs),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Icon(icon, size: 15, color: fg),
            const SizedBox(width: AppSpacing.xs),
            Flexible(
              child: Text(
                label,
                style: theme.textTheme.labelMedium?.copyWith(
                  color: fg,
                  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
