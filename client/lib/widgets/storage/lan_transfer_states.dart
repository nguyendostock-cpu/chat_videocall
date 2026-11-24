import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Interrupted (`60%`), completed, error, and SAS display views for [LanTransferProgressCard].
class LanTransferInterruptedView extends StatelessWidget {
  const LanTransferInterruptedView({
    required this.session,
    required this.minTarget,
    required this.locale,
    required this.onResumeFromCheckpoint,
    required this.onCancelAndRollback,
    super.key,
  });

  final LanTransferSessionState session;
  final double minTarget;
  final String locale;
  final VoidCallback onResumeFromCheckpoint;
  final VoidCallback onCancelAndRollback;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final pct = session.percent.clamp(0, 100);
    final notice = L10nKeys.resolveParams(
      L10nKeys.lanTransferInterrupted,
      <String, String>{
        'percent': '$pct',
        'done': '${session.doneChunks}',
        'total': '${session.totalChunks}',
      },
      locale: locale,
    );
    final resumeLabel = L10nKeys.resolveParams(
      L10nKeys.lanTransferResumeAction,
      <String, String>{'percent': '$pct'},
      locale: locale,
    );
    final rollbackLabel = L10nKeys.resolve(L10nKeys.lanTransferRollbackAction, locale: locale);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Semantics(
          liveRegion: true,
          child: DecoratedBox(
            decoration: BoxDecoration(
              color: semantic.e2eeWarningContainer,
              borderRadius: BorderRadius.circular(AppRadii.sm),
            ),
            child: Padding(
              padding: const EdgeInsets.all(AppSpacing.md),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Icon(Icons.wifi_off, color: semantic.onE2eeWarningContainer),
                  const SizedBox(width: AppSpacing.sm),
                  Expanded(
                    child: Text(
                      notice,
                      style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                        color: semantic.onE2eeWarningContainer,
                        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
        const SizedBox(height: AppSpacing.md),
        LinearProgressIndicator(value: pct / 100.0, color: semantic.transferAccent),
        const SizedBox(height: AppSpacing.md),
        Wrap(
          spacing: AppSpacing.sm,
          runSpacing: AppSpacing.sm,
          children: <Widget>[
            ConstrainedBox(
              constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
              child: FilledButton.icon(
                style: FilledButton.styleFrom(
                  backgroundColor: semantic.transferAccent,
                  foregroundColor: semantic.onTransferAccent,
                ),
                onPressed: onResumeFromCheckpoint,
                icon: const Icon(Icons.play_arrow),
                label: Text(resumeLabel),
              ),
            ),
            ConstrainedBox(
              constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
              child: OutlinedButton.icon(
                onPressed: () async {
                  final ok = await showAdaptiveConfirmDialog(
                    context: context,
                    title: rollbackLabel,
                    message: notice,
                    confirmLabel: rollbackLabel,
                    isDestructive: true,
                  );
                  if (ok == true) onCancelAndRollback();
                },
                icon: const Icon(Icons.undo),
                label: Text(rollbackLabel),
              ),
            ),
          ],
        ),
      ],
    );
  }
}

/// Completed summary or rollback confirmation view for [LanTransferProgressCard].
class LanTransferCompletedView extends StatelessWidget {
  const LanTransferCompletedView({
    required this.session,
    required this.minTarget,
    required this.locale,
    required this.onRestart,
    super.key,
  });

  final LanTransferSessionState session;
  final double minTarget;
  final String locale;
  final VoidCallback onRestart;

  @override
  Widget build(BuildContext context) {
    final semantic = AppSemanticColors.of(context);
    final summary = session.mergedMessages == 0 && session.existingDbIntact && session.percent < 100
        ? L10nKeys.resolve(L10nKeys.lanTransferRollbackDone, locale: locale)
        : L10nKeys.resolveParams(
            L10nKeys.backupDoneSummary,
            <String, String>{
              'merged': '${session.mergedMessages}',
              'dedup': '${session.deduplicatedMessages}',
              'tombstones': '${session.tombstonesApplied}',
            },
            locale: locale,
          );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        DecoratedBox(
          decoration: BoxDecoration(
            color: semantic.e2eeVerifiedContainer,
            borderRadius: BorderRadius.circular(AppRadii.sm),
          ),
          child: Padding(
            padding: const EdgeInsets.all(AppSpacing.md),
            child: Text(
              summary,
              style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                color: semantic.onE2eeVerifiedContainer,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ),
        const SizedBox(height: AppSpacing.md),
        ConstrainedBox(
          constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
          child: OutlinedButton(
            onPressed: onRestart,
            child: Text(L10nKeys.resolve(L10nKeys.lanTransferSendRole, locale: locale)),
          ),
        ),
      ],
    );
  }
}

/// High-contrast 6-digit SAS verification code box (`XXX-XXX`) for MITM prevention.
class LanSasDisplayBox extends StatelessWidget {
  const LanSasDisplayBox({
    required this.sasCode,
    required this.locale,
    super.key,
  });

  final String sasCode;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final trimmed = sasCode.trim();
    if (trimmed.isEmpty) {
      return Semantics(
        liveRegion: true,
        child: DecoratedBox(
          decoration: BoxDecoration(
            color: colors.surfaceContainerHigh,
            borderRadius: BorderRadius.circular(AppRadii.sm),
            border: Border.all(color: colors.outlineVariant),
          ),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppSpacing.md, vertical: AppSpacing.sm),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                const SizedBox(
                  width: 16,
                  height: 16,
                  child: CircularProgressIndicator(strokeWidth: 2),
                ),
                const SizedBox(width: AppSpacing.sm),
                Flexible(
                  child: Text(
                    L10nKeys.resolve(L10nKeys.lanTransferWaitingPeer, locale: locale),
                    style: Theme.of(context).textTheme.bodyMedium,
                    textAlign: TextAlign.center,
                  ),
                ),
              ],
            ),
          ),
        ),
      );
    }
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        Text(
          L10nKeys.resolve(L10nKeys.lanTransferSasLabel, locale: locale),
          style: Theme.of(context).textTheme.labelMedium,
        ),
        const SizedBox(height: AppSpacing.xs),
        DecoratedBox(
          decoration: BoxDecoration(
            color: colors.surfaceContainerHigh,
            borderRadius: BorderRadius.circular(AppRadii.sm),
            border: Border.all(color: colors.outlineVariant),
          ),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppSpacing.lg, vertical: AppSpacing.sm),
            child: Text(
              trimmed,
              style: const TextStyle(
                fontSize: 24,
                fontWeight: FontWeight.w700,
                letterSpacing: 3.0,
                fontFamilyFallback: <String>['SF Mono', 'Consolas', 'Roboto Mono', 'monospace'],
                fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ),
      ],
    );
  }
}
