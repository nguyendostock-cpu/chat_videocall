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

typedef _S = L10nStorageMessages;

/// Presents [StorageCleanupConsentDialog] adaptively as BottomSheet (`< 720px`) or Dialog (`>= 720px`).
Future<StorageCleanupPlan?> showStorageCleanupConsentDialog({
  required BuildContext context,
  required StorageHealthState health,
  String? conversationIdFilter,
  VoidCallback? onOpenBackupBeforeCleanup,
  String locale = L10nKeys.localeVi,
}) {
  final dlg = StorageCleanupConsentDialog(
    health: health,
    conversationIdFilter: conversationIdFilter,
    onOpenBackupBeforeCleanup: onOpenBackupBeforeCleanup,
    locale: locale,
  );
  if (MediaQuery.sizeOf(context).width < AppBreakpoints.mediumMinWidth) {
    return showModalBottomSheet<StorageCleanupPlan>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (c) => SafeArea(
        child: SingleChildScrollView(
          padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(c).bottom),
          child: dlg,
        ),
      ),
    );
  }
  return showDialog<StorageCleanupPlan>(
    context: context,
    builder: (_) => Dialog(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 480),
        child: SingleChildScrollView(child: dlg),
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
  final List<bool> _sel = <bool>[true, true, false, true];
  bool _awaiting = false;

  static const List<(Key, String, String)> _items = <(Key, String, String)>[
    (kCleanupTempCheckboxKey, _S.cleanupItemTempTitle, _S.cleanupItemTempSubtitle),
    (
      kCleanupRecoverableCheckboxKey,
      _S.cleanupItemRecoverableTitle,
      _S.cleanupItemRecoverableSubtitle,
    ),
    (kCleanupLocalOnlyCheckboxKey, _S.cleanupItemLocalOnlyTitle, _S.cleanupItemLocalOnlyWarning),
    (kCleanupSqliteCheckboxKey, _S.cleanupItemSqliteTitle, _S.cleanupItemSqliteSubtitle),
  ];

  StorageCleanupPlan _plan(bool ack) => StorageCleanupPlan(
        cleanOrphansAndTemp: _sel[0],
        cleanRecoverableMediaUnder14d: _sel[1],
        cleanLocalOnlyMediaOver14d: _sel[2],
        explicitPermanentLossAck: ack,
        optimizeSqliteInPlace: _sel[3],
        conversationIdFilter: widget.conversationIdFilter,
      );

  Future<void> _confirm() async {
    final plan = _plan(false);
    if (!plan.hasAnySelection || widget.health.isClearing || _awaiting) return;
    if (!_sel[2]) {
      Navigator.of(context).pop(plan);
      return;
    }
    setState(() => _awaiting = true);
    final ok = await showAdaptiveConfirmDialog(
      context: context,
      title: _t(_S.cleanupDestructiveTitle),
      message: _t(_S.cleanupDestructiveBody),
      confirmLabel: _t(_S.cleanupDestructiveConfirm),
      cancelLabel: _t(L10nKeys.callActionCancel),
      isDestructive: true,
    );
    if (!mounted) return;
    setState(() => _awaiting = false);
    if (ok == true) Navigator.of(context).pop(_plan(true));
  }

  String _t(String k) => L10nKeys.resolve(k, locale: widget.locale);
  String _tp(String k, String p, String v) =>
      L10nKeys.resolveParams(k, <String, String>{p: v}, locale: widget.locale);

  Widget _tile(int idx, int bytes, [TextStyle? st]) {
    final colors = Theme.of(context).colorScheme;
    final (k, tKey, sKey) = _items[idx];
    return CheckboxListTile(
      key: k,
      dense: true,
      visualDensity: VisualDensity.compact,
      contentPadding: EdgeInsets.zero,
      controlAffinity: ListTileControlAffinity.leading,
      activeColor: idx == 2 ? colors.error : null,
      checkColor: idx == 2 ? colors.onError : null,
      value: _sel[idx],
      onChanged: (next) => setState(() => _sel[idx] = next ?? false),
      title: Text(_t(tKey), style: st),
      subtitle: Text(_tp(sKey, 'size', formatFileSize(bytes)), style: st),
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final bd = widget.health.breakdown;
    final fid = widget.conversationIdFilter;
    final room =
        fid == null ? null : bd?.perConversation.where((c) => c.conversationId == fid).firstOrNull;
    final plan = _plan(false);
    final est = plan.estimatedReclaimBytes(
      breakdown: bd,
      fallbackRecoverableBytes: widget.health.reclaimableMediaBytes,
    );
    final muted = theme.textTheme.bodySmall?.copyWith(color: colors.onSurfaceVariant);
    final errSt = theme.textTheme.bodySmall
        ?.copyWith(color: colors.onErrorContainer, fontWeight: FontWeight.w600);
    final recB = room?.recoverableUnder14dBytes ??
        bd?.recoverableUnder14dBytes ??
        widget.health.reclaimableMediaBytes;
    final localB = room?.localOnlyOver14dBytes ?? bd?.localOnlyOver14dBytes ?? 0;

    return Padding(
      padding: const EdgeInsets.all(AppSpacing.md),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Text(_t(_S.cleanupDialogTitle), style: theme.textTheme.titleMedium),
          const SizedBox(height: AppSpacing.xs),
          Text(_t(_S.cleanupDialogSubtitle), style: muted),
          if (fid != null)
            Text(
              _tp(
                _S.perRoomFilterLabel,
                'room',
                safeConversationTitle(
                  title: room?.title ?? fid,
                  isGroup: false,
                  fallbackIfEmpty:
                      widget.locale == L10nKeys.localeEn ? 'Conversation' : 'Cuộc trò chuyện',
                ),
              ),
              style: theme.textTheme.labelMedium?.copyWith(color: colors.primary),
            ),
          if (widget.health.isFallbackProbe) Text(_t(_S.probeFallbackNotice), style: muted),
          const SizedBox(height: AppSpacing.sm),
          _tile(0, room != null ? 0 : (bd?.tempAndThumbnailsBytes ?? 0)),
          _tile(1, recB),
          Card(
            color: colors.errorContainer,
            margin: EdgeInsets.zero,
            child: Padding(
              padding: const EdgeInsets.all(AppSpacing.sm),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.end,
                children: <Widget>[
                  _tile(2, localB, errSt),
                  if (widget.onOpenBackupBeforeCleanup != null)
                    OutlinedButton.icon(
                      key: kCleanupBackupFirstButtonKey,
                      style: OutlinedButton.styleFrom(foregroundColor: colors.onErrorContainer),
                      onPressed: () {
                        final cb = widget.onOpenBackupBeforeCleanup;
                        Navigator.of(context).pop();
                        cb?.call();
                      },
                      icon: const Icon(Icons.backup_outlined, size: 16),
                      label: Text(_t(_S.cleanupActionBackupFirst)),
                    ),
                ],
              ),
            ),
          ),
          _tile(3, bd?.sqliteReclaimableBytes ?? 0),
          const SizedBox(height: AppSpacing.sm),
          Semantics(
            key: kCleanupLiveSummaryKey,
            liveRegion: true,
            container: true,
            child: Container(
              color: colors.surfaceContainerHighest,
              padding: const EdgeInsets.all(AppSpacing.sm),
              child: Text(
                _tp(_S.cleanupLiveSummary, 'size', formatFileSize(est)),
                style: theme.textTheme.bodySmall?.copyWith(fontWeight: FontWeight.w600),
              ),
            ),
          ),
          const SizedBox(height: AppSpacing.md),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: <Widget>[
              TextButton(
                onPressed: _awaiting ? null : () => Navigator.of(context).pop(),
                child: Text(_t(L10nKeys.callActionCancel)),
              ),
              const SizedBox(width: AppSpacing.sm),
              FilledButton(
                key: kCleanupConfirmButtonKey,
                style: _sel[2]
                    ? FilledButton.styleFrom(
                        backgroundColor: colors.error,
                        foregroundColor: colors.onError,
                      )
                    : null,
                onPressed: plan.hasAnySelection && !widget.health.isClearing && !_awaiting
                    ? _confirm
                    : null,
                child: widget.health.isClearing
                    ? const AdaptiveLoadingIndicator(size: 16)
                    : Text(_t(_S.cleanupConfirmAction)),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
