import 'package:chat_client/entities/storage/storage_backup_entities.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_semantic_colors.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';

/// Encrypted local AEAD backup export/import form with strength indicator & `%` progress (`US-032`).
class BackupPasswordForm extends StatefulWidget {
  const BackupPasswordForm({
    required this.state,
    required this.onModeChanged,
    required this.onSubmitExport,
    required this.onSubmitImport,
    this.isLowStorage = false,
    this.locale = L10nKeys.localeVi,
    super.key,
  });

  final BackupProgressState state;
  final ValueChanged<BackupTransferMode> onModeChanged;
  final void Function(String path, String passphrase) onSubmitExport;
  final void Function(String path, String passphrase) onSubmitImport;
  final bool isLowStorage;
  final String locale;

  @override
  State<BackupPasswordForm> createState() => _BackupPasswordFormState();
}

class _BackupPasswordFormState extends State<BackupPasswordForm> {
  final _pathController = TextEditingController(text: 'chat_backup.cchatbak');
  final _passController = TextEditingController();
  final _confirmController = TextEditingController();
  bool _obscurePass = true;
  bool _obscureConfirm = true;
  String? _localValidationError;

  @override
  void dispose() {
    _pathController.dispose();
    _passController.dispose();
    _confirmController.dispose();
    super.dispose();
  }

  void _submit() {
    final path = _pathController.text.trim();
    final pass = _passController.text;
    if (path.isEmpty) {
      setState(() => _localValidationError = L10nKeys.resolve(L10nKeys.backupEmptyHint));
      return;
    }
    if (pass.length < 10) {
      setState(
        () => _localValidationError = L10nKeys.resolve(
          L10nKeys.backupStrengthWeak,
          locale: widget.locale,
        ),
      );
      return;
    }
    if (widget.state.mode == BackupTransferMode.export && pass != _confirmController.text) {
      setState(
        () => _localValidationError = L10nKeys.resolve(
          L10nKeys.backupInvalidPassphrase,
          locale: widget.locale,
        ),
      );
      return;
    }
    setState(() => _localValidationError = null);
    if (widget.state.mode == BackupTransferMode.export) {
      widget.onSubmitExport(path, pass);
    } else {
      widget.onSubmitImport(path, pass);
    }
  }

  @override
  Widget build(BuildContext context) {
    final state = widget.state;
    final semantic = AppSemanticColors.of(context);
    final isDesktop = AppBreakpoints.isDesktopContext(context);
    final minTarget = isDesktop ? AppSpacing.minDesktopTarget : AppSpacing.minTouchTarget;
    final isExport = state.mode == BackupTransferMode.export;
    final isRunning = state.phase == BackupTransferPhase.running;
    final strength = BackupProgressState.evaluateStrength(_passController.text);
    final displayError = _localValidationError ?? state.errorMessage;
    final exportBlocked = isExport && widget.isLowStorage;

    return Card(
      child: Padding(
        padding: const EdgeInsets.all(AppSpacing.lg),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            SegmentedButton<BackupTransferMode>(
              showSelectedIcon: false,
              segments: <ButtonSegment<BackupTransferMode>>[
                ButtonSegment<BackupTransferMode>(
                  value: BackupTransferMode.export,
                  label: Text(
                    L10nKeys.resolve(L10nKeys.backupTabExport, locale: widget.locale),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                ButtonSegment<BackupTransferMode>(
                  value: BackupTransferMode.import,
                  label: Text(
                    L10nKeys.resolve(L10nKeys.backupTabImport, locale: widget.locale),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ],
              selected: <BackupTransferMode>{state.mode},
              onSelectionChanged: isRunning ? null : (sel) => widget.onModeChanged(sel.first),
            ),
            const SizedBox(height: AppSpacing.md),
            TextField(
              controller: _pathController,
              enabled: !isRunning,
              decoration: const InputDecoration(
                labelText: 'Tệp sao lưu (.cchatbak)',
                border: OutlineInputBorder(),
                isDense: true,
              ),
            ),
            const SizedBox(height: AppSpacing.sm),
            TextField(
              controller: _passController,
              enabled: !isRunning,
              obscureText: _obscurePass,
              onChanged: (_) => setState(() => _localValidationError = null),
              decoration: InputDecoration(
                labelText: L10nKeys.resolve(L10nKeys.backupPassphraseLabel, locale: widget.locale),
                border: const OutlineInputBorder(),
                isDense: true,
                suffixIcon: IconButton(
                  constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
                  onPressed: () => setState(() => _obscurePass = !_obscurePass),
                  icon: Icon(
                    _obscurePass ? Icons.visibility_outlined : Icons.visibility_off_outlined,
                  ),
                ),
              ),
            ),
            const SizedBox(height: AppSpacing.xs),
            _StrengthIndicatorRow(strength: strength, locale: widget.locale),
            if (isExport) ...<Widget>[
              const SizedBox(height: AppSpacing.sm),
              TextField(
                controller: _confirmController,
                enabled: !isRunning,
                obscureText: _obscureConfirm,
                onChanged: (_) => setState(() => _localValidationError = null),
                decoration: InputDecoration(
                  labelText: L10nKeys.resolve(
                    L10nKeys.backupPassphraseConfirmLabel,
                    locale: widget.locale,
                  ),
                  border: const OutlineInputBorder(),
                  isDense: true,
                  suffixIcon: IconButton(
                    constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
                    onPressed: () => setState(() => _obscureConfirm = !_obscureConfirm),
                    icon: Icon(
                      _obscureConfirm ? Icons.visibility_outlined : Icons.visibility_off_outlined,
                    ),
                  ),
                ),
              ),
            ],
            const SizedBox(height: AppSpacing.sm),
            Row(
              children: <Widget>[
                Icon(Icons.warning_amber, size: 16, color: semantic.onWarningContainer),
                const SizedBox(width: AppSpacing.xs),
                Expanded(
                  child: Text(
                    L10nKeys.resolve(L10nKeys.backupPassphraseWarning, locale: widget.locale),
                    style: Theme.of(context).textTheme.bodySmall,
                  ),
                ),
              ],
            ),
            if (displayError != null) ...<Widget>[
              const SizedBox(height: AppSpacing.sm),
              Text(
                displayError,
                style: Theme.of(context)
                    .textTheme
                    .bodySmall
                    ?.copyWith(color: Theme.of(context).colorScheme.error),
              ),
            ],
            if (isRunning) _buildRunningProgress(context, semantic, state),
            if (state.phase == BackupTransferPhase.completed)
              _buildCompletedSummary(context, state),
            const SizedBox(height: AppSpacing.md),
            ConstrainedBox(
              constraints: BoxConstraints(minWidth: minTarget, minHeight: minTarget),
              child: FilledButton.icon(
                onPressed: isRunning || exportBlocked ? null : _submit,
                icon: isRunning
                    ? const AdaptiveLoadingIndicator(size: 16)
                    : Icon(isExport ? Icons.upload_file : Icons.download),
                label: Text(
                  L10nKeys.resolve(
                    isExport ? L10nKeys.backupExportStart : L10nKeys.backupImportStart,
                    locale: widget.locale,
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildRunningProgress(
    BuildContext context,
    AppSemanticColors semantic,
    BackupProgressState state,
  ) {
    final pct = state.percent.clamp(0, 100);
    return Padding(
      padding: const EdgeInsets.only(top: AppSpacing.md),
      child: Semantics(
        liveRegion: true,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            LinearProgressIndicator(value: pct / 100.0, color: semantic.transferAccent),
            const SizedBox(height: AppSpacing.xs),
            Text(
              '$pct% • ${state.processedMessages} / ${state.totalMessages}',
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildCompletedSummary(BuildContext context, BackupProgressState state) {
    final semantic = AppSemanticColors.of(context);
    final summary = L10nKeys.resolveParams(
      L10nKeys.backupDoneSummary,
      <String, String>{
        'merged': '${state.mergedCount}',
        'dedup': '${state.deduplicatedCount}',
        'tombstones': '${state.tombstonesApplied}',
      },
      locale: widget.locale,
    );
    return Padding(
      padding: const EdgeInsets.only(top: AppSpacing.md),
      child: DecoratedBox(
        decoration: BoxDecoration(
          color: semantic.e2eeVerifiedContainer,
          borderRadius: BorderRadius.circular(AppRadii.sm),
        ),
        child: Padding(
          padding: const EdgeInsets.all(AppSpacing.sm),
          child: Text(
            summary,
            style: Theme.of(context).textTheme.bodySmall?.copyWith(
              color: semantic.onE2eeVerifiedContainer,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      ),
    );
  }
}

class _StrengthIndicatorRow extends StatelessWidget {
  const _StrengthIndicatorRow({
    required this.strength,
    required this.locale,
  });

  final PassphraseStrength strength;
  final String locale;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    final semantic = AppSemanticColors.of(context);
    final (icon, color, key) = switch (strength) {
      PassphraseStrength.weak => (Icons.error_outline, colors.error, L10nKeys.backupStrengthWeak),
      PassphraseStrength.medium => (
          Icons.shield_outlined,
          semantic.onWarningContainer,
          L10nKeys.backupStrengthMedium,
        ),
      PassphraseStrength.strong => (
          Icons.verified_user,
          semantic.onE2eeVerifiedContainer,
          L10nKeys.backupStrengthStrong,
        ),
    };
    return Row(
      children: <Widget>[
        Icon(icon, size: 16, color: color),
        const SizedBox(width: AppSpacing.xs),
        Expanded(
          child: Text(
            L10nKeys.resolve(key, locale: locale),
            style: Theme.of(context).textTheme.bodySmall?.copyWith(color: color),
          ),
        ),
      ],
    );
  }
}
