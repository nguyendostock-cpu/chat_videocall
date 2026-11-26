import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/entities/storage/storage_management_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/l10n/l10n_storage_messages.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_formatters.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

const Key kCleanupTempCheckboxKey = Key('storage_cleanup_cb_temp');
const Key kCleanupRecoverableCheckboxKey = Key('storage_cleanup_cb_recoverable');
const Key kCleanupLocalOnlyCheckboxKey = Key('storage_cleanup_cb_local_only');
const Key kCleanupSqliteCheckboxKey = Key('storage_cleanup_cb_sqlite');
const Key kCleanupBackupFirstButtonKey = Key('storage_cleanup_backup_first_btn');
const Key kCleanupConfirmButtonKey = Key('storage_cleanup_confirm_btn');
const Key kCleanupLiveSummaryKey = Key('storage_cleanup_live_summary');

/// Presents [StorageCleanupConsentDialog] adaptively as a BottomSheet (`< 720px`) or centered
/// Dialog (`maxWidth: 480`, `>= 720px`) per `S-Phase 1` UX contract.
Future<StorageCleanupPlan?> showStorageCleanupConsentDialog({
  required BuildContext context,
  required StorageHealthState health,
  String? conversationIdFilter,
  VoidCallback? onOpenBackupBeforeCleanup,
  String locale = L10nKeys.localeVi,
}) {
  final width = MediaQuery.sizeOf(context).width;
  final dialog = StorageCleanupConsentDialog(
    health: health,
    conversationIdFilter: conversationIdFilter,
    onOpenBackupBeforeCleanup: onOpenBackupBeforeCleanup,
    locale: locale,
  );
  if (width < AppBreakpoints.mediumMinWidth) {
    return showModalBottomSheet<StorageCleanupPlan>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (sheetContext) => SafeArea(
        child: SingleChildScrollView(
          padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(sheetContext).bottom),
          child: dialog,
        ),
      ),
    );
  }
  return showDialog<StorageCleanupPlan>(
    context: context,
    builder: (_) => Dialog(
      insetPadding: const EdgeInsets.all(AppSpacing.xxl),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 480),
        child: SingleChildScrollView(child: dialog),
      ),
    ),
  );
}

/// Consent-first 4-category storage cleanup dialog (`S-Phase 1`, `STO-01/03`).
class StorageCleanupConsentDialog extends StatefulWidget {
  const StorageCleanupConsentDialog({
    required this.health,
    this.conversationIdFilter,
    this.onOpenBackupBeforeCleanup,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final StorageHealthState health;
  final String? conversationIdFilter;
  final VoidCallback? onOpenBackupBeforeCleanup;
  final String locale;

  @override
  State<StorageCleanupConsentDialog> createState() => _StorageCleanupConsentDialogState();
}

class _StorageCleanupConsentDialogState extends State<StorageCleanupConsentDialog> {
  bool _cleanTemp = true;
  bool _cleanRecoverable = true;
  bool _cleanLocalOnly = false;
  bool _optimizeSqlite = true;
  bool _awaitingDestructiveConfirm = false;

  StorageCleanupPlan _buildPlan({required bool permanentLossAck}) {
    return StorageCleanupPlan(
      cleanOrphansAndTemp: _cleanTemp,
      cleanRecoverableMediaUnder14d: _cleanRecoverable,
      cleanLocalOnlyMediaOver14d: _cleanLocalOnly,
      explicitPermanentLossAck: permanentLossAck,
      optimizeSqliteInPlace: _optimizeSqlite,
      conversationIdFilter: widget.conversationIdFilter,
    );
  }

  Future<void> _handleConfirm() async {
    final plan = _buildPlan(permanentLossAck: false);
    if (!plan.hasAnySelection || widget.health.isClearing || _awaitingDestructiveConfirm) return;

    if (_cleanLocalOnly) {
      setState(() => _awaitingDestructiveConfirm = true);
      final confirmed = await showAdaptiveConfirmDialog(
        context: context,
        title: _t(L10nStorageMessages.cleanupDestructiveTitle),
        message: _t(L10nStorageMessages.cleanupDestructiveBody),
        confirmLabel: _t(L10nStorageMessages.cleanupDestructiveConfirm),
        cancelLabel: _t(L10nKeys.callActionCancel),
        isDestructive: true,
      );
      if (!mounted) return;
      setState(() => _awaitingDestructiveConfirm = false);
      if (confirmed != true) return;
      Navigator.of(context).pop(_buildPlan(permanentLossAck: true));
      return;
    }

    Navigator.of(context).pop(plan);
  }

  void _handleBackupFirst() {
    final callback = widget.onOpenBackupBeforeCleanup;
    Navigator.of(context).pop();
    callback?.call();
  }

  String _t(String key) => L10nKeys.resolve(key, locale: widget.locale);

  String _tp(String key, Map<String, String> params) =>
      L10nKeys.resolveParams(key, params, locale: widget.locale);

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final breakdown = widget.health.breakdown;
    final plan = _buildPlan(permanentLossAck: false);
    final estimatedBytes = plan.estimatedReclaimBytes(
      breakdown: breakdown,
      fallbackRecoverableBytes: widget.health.reclaimableMediaBytes,
    );
    final tempBytes = breakdown?.tempAndThumbnailsBytes ?? 0;
    final recoverableBytes =
        breakdown?.recoverableUnder14dBytes ?? widget.health.reclaimableMediaBytes;
    final localOnlyBytes = breakdown?.localOnlyOver14dBytes ?? 0;
    final sqliteBytes = breakdown?.sqliteReclaimableBytes ?? 0;
    final canSubmit =
        plan.hasAnySelection && !widget.health.isClearing && !_awaitingDestructiveConfirm;

    return Padding(
      padding: const EdgeInsets.all(AppSpacing.md),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Text(_t(L10nStorageMessages.cleanupDialogTitle), style: theme.textTheme.titleMedium),
          const SizedBox(height: AppSpacing.xs),
          Text(
            _t(L10nStorageMessages.cleanupDialogSubtitle),
            style: theme.textTheme.bodySmall?.copyWith(color: colors.onSurfaceVariant),
          ),
          if (widget.health.isFallbackProbe) ...<Widget>[
            const SizedBox(height: AppSpacing.xs),
            Text(
              _t(L10nStorageMessages.probeFallbackNotice),
              style: theme.textTheme.bodySmall?.copyWith(color: colors.onSurfaceVariant),
            ),
          ],
          const SizedBox(height: AppSpacing.sm),
          CheckboxListTile(
            key: kCleanupTempCheckboxKey,
            dense: true,
            visualDensity: VisualDensity.compact,
            contentPadding: EdgeInsets.zero,
            controlAffinity: ListTileControlAffinity.leading,
            value: _cleanTemp,
            onChanged: (v) => setState(() => _cleanTemp = v ?? false),
            title: Text(_t(L10nStorageMessages.cleanupItemTempTitle)),
            subtitle: Text(
              _tp(
                L10nStorageMessages.cleanupItemTempSubtitle,
                <String, String>{'size': formatFileSize(tempBytes)},
              ),
            ),
          ),
          CheckboxListTile(
            key: kCleanupRecoverableCheckboxKey,
            dense: true,
            visualDensity: VisualDensity.compact,
            contentPadding: EdgeInsets.zero,
            controlAffinity: ListTileControlAffinity.leading,
            value: _cleanRecoverable,
            onChanged: (v) => setState(() => _cleanRecoverable = v ?? false),
            title: Text(_t(L10nStorageMessages.cleanupItemRecoverableTitle)),
            subtitle: Text(
              _tp(
                L10nStorageMessages.cleanupItemRecoverableSubtitle,
                <String, String>{'size': formatFileSize(recoverableBytes)},
              ),
            ),
          ),
          const SizedBox(height: AppSpacing.xs),
          Material(
            color: colors.errorContainer,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(AppRadii.md),
              side: BorderSide(color: colors.error.withValues(alpha: 0.35)),
            ),
            clipBehavior: Clip.antiAlias,
            child: Padding(
              padding: const EdgeInsets.all(AppSpacing.sm),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  CheckboxListTile(
                    key: kCleanupLocalOnlyCheckboxKey,
                    dense: true,
                    visualDensity: VisualDensity.compact,
                    contentPadding: EdgeInsets.zero,
                    controlAffinity: ListTileControlAffinity.leading,
                    activeColor: colors.error,
                    checkColor: colors.onError,
                    value: _cleanLocalOnly,
                    onChanged: (v) => setState(() => _cleanLocalOnly = v ?? false),
                    title: Text(
                      _t(L10nStorageMessages.cleanupItemLocalOnlyTitle),
                      style: theme.textTheme.bodyMedium?.copyWith(
                        color: colors.onErrorContainer,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    subtitle: Text(
                      _tp(
                        L10nStorageMessages.cleanupItemLocalOnlyWarning,
                        <String, String>{'size': formatFileSize(localOnlyBytes)},
                      ),
                      style: theme.textTheme.bodySmall?.copyWith(
                        color: colors.onErrorContainer,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                  if (widget.onOpenBackupBeforeCleanup != null)
                    Align(
                      alignment: Alignment.centerRight,
                      child: OutlinedButton.icon(
                        key: kCleanupBackupFirstButtonKey,
                        style: OutlinedButton.styleFrom(
                          foregroundColor: colors.onErrorContainer,
                          visualDensity: VisualDensity.compact,
                          side: BorderSide(color: colors.onErrorContainer.withValues(alpha: 0.45)),
                        ),
                        onPressed: _handleBackupFirst,
                        icon: const Icon(Icons.backup_outlined, size: 16),
                        label: Text(_t(L10nStorageMessages.cleanupActionBackupFirst)),
                      ),
                    ),
                ],
              ),
            ),
          ),
          const SizedBox(height: AppSpacing.xs),
          CheckboxListTile(
            key: kCleanupSqliteCheckboxKey,
            dense: true,
            visualDensity: VisualDensity.compact,
            contentPadding: EdgeInsets.zero,
            controlAffinity: ListTileControlAffinity.leading,
            value: _optimizeSqlite,
            onChanged: (v) => setState(() => _optimizeSqlite = v ?? false),
            title: Text(_t(L10nStorageMessages.cleanupItemSqliteTitle)),
            subtitle: Text(
              _tp(
                L10nStorageMessages.cleanupItemSqliteSubtitle,
                <String, String>{'size': formatFileSize(sqliteBytes)},
              ),
            ),
          ),
          const SizedBox(height: AppSpacing.sm),
          Semantics(
            key: kCleanupLiveSummaryKey,
            liveRegion: true,
            container: true,
            child: DecoratedBox(
              decoration: BoxDecoration(
                color: colors.surfaceContainerHighest,
                borderRadius: BorderRadius.circular(AppRadii.sm),
              ),
              child: Padding(
                padding: const EdgeInsets.all(AppSpacing.sm),
                child: Text(
                  _tp(
                    L10nStorageMessages.cleanupLiveSummary,
                    <String, String>{'size': formatFileSize(estimatedBytes)},
                  ),
                  style: theme.textTheme.bodySmall?.copyWith(fontWeight: FontWeight.w600),
                ),
              ),
            ),
          ),
          const SizedBox(height: AppSpacing.md),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: <Widget>[
              TextButton(
                onPressed: _awaitingDestructiveConfirm ? null : () => Navigator.of(context).pop(),
                child: Text(_t(L10nKeys.callActionCancel)),
              ),
              const SizedBox(width: AppSpacing.sm),
              FilledButton(
                key: kCleanupConfirmButtonKey,
                style: _cleanLocalOnly
                    ? FilledButton.styleFrom(
                        backgroundColor: colors.error,
                        foregroundColor: colors.onError,
                      )
                    : null,
                onPressed: canSubmit ? _handleConfirm : null,
                child: widget.health.isClearing
                    ? const AdaptiveLoadingIndicator(size: 16)
                    : Text(_t(L10nStorageMessages.cleanupConfirmAction)),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
