import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

const Key kStorageAutoCleanSwitchKey = Key('storage_policy_auto_clean_switch');

/// Card configuring soft media cache quota (`250 MB`..`2 GB`) and opt-in
/// `AUTO_CLEAN_RECOVERABLE_UNDER_14D` (default OFF = `ASK_BEFORE_FREE`).
class StoragePolicyCard extends StatelessWidget {
  const StoragePolicyCard({
    required this.policy,
    required this.onPolicyChanged,
    this.isSaving = false,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final StoragePolicy policy;
  final ValueChanged<StoragePolicy> onPolicyChanged;
  final bool isSaving;
  final String locale;

  String _t(String key) => L10nKeys.resolve(key, locale: locale);

  String _quotaLabel(int bytes) {
    if (bytes >= kMediaQuota2Gb) return '2 GB';
    if (bytes >= kMediaQuota1Gb) return '1 GB';
    if (bytes >= kMediaQuota500Mb) return '500 MB';
    return '250 MB';
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final autoCleanEnabled = policy.cleanupMode == StorageCleanupMode.autoCleanRecoverableUnder14d;

    return Card(
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.lg),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Row(
              children: <Widget>[
                Icon(Icons.tune, size: 20, color: colors.primary),
                const SizedBox(width: AppSpacing.sm),
                Expanded(
                  child:
                      Text(_t(L10nStorageMessages.policyTitle), style: theme.textTheme.titleMedium),
                ),
                if (isSaving) const AdaptiveLoadingIndicator(size: 16),
              ],
            ),
            const SizedBox(height: AppSpacing.md),
            Text(_t(L10nStorageMessages.policyQuotaLabel), style: theme.textTheme.titleSmall),
            const SizedBox(height: AppSpacing.sm),
            Wrap(
              spacing: AppSpacing.sm,
              runSpacing: AppSpacing.xs,
              children: kMediaCacheQuotaOptionsBytes.map((bytes) {
                final selected = policy.mediaCacheQuotaBytes == bytes;
                return ChoiceChip(
                  label: Text(
                    _quotaLabel(bytes),
                    style: const TextStyle(
                      fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
                    ),
                  ),
                  selected: selected,
                  onSelected: isSaving
                      ? null
                      : (chosen) {
                          if (!chosen || selected) return;
                          onPolicyChanged(
                            StoragePolicy(
                              cleanupMode: policy.cleanupMode,
                              mediaCacheQuotaBytes: bytes,
                            ),
                          );
                        },
                );
              }).toList(growable: false),
            ),
            const Divider(height: AppSpacing.xl),
            Row(
              children: <Widget>[
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        _t(L10nStorageMessages.policyAutoCleanTitle),
                        style: theme.textTheme.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                      ),
                      const SizedBox(height: AppSpacing.xs),
                      Text(
                        _t(L10nStorageMessages.policyAutoCleanSubtitle),
                        style: theme.textTheme.bodySmall?.copyWith(color: colors.onSurfaceVariant),
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: AppSpacing.sm),
                Switch.adaptive(
                  key: kStorageAutoCleanSwitchKey,
                  value: autoCleanEnabled,
                  onChanged: isSaving
                      ? null
                      : (enabled) => onPolicyChanged(
                            StoragePolicy(
                              cleanupMode: enabled
                                  ? StorageCleanupMode.autoCleanRecoverableUnder14d
                                  : StorageCleanupMode.askBeforeFree,
                              mediaCacheQuotaBytes: policy.mediaCacheQuotaBytes,
                            ),
                          ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
